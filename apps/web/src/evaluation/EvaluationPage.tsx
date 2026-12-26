// How the project's reads are doing (L13-T01, PLAN 7.2): how many were
// answered, in which mode, what they sent, and which step the time went to.
//
// The figures are the Hub's, shown as they come. A search the Hub had to do
// without vectors is a row of its own and never counted as hybrid; reads it
// did not answer are listed apart, so a quick refusal cannot make the
// answers look faster. The Hub cannot see the network or the AI client's
// own work, and the page says where those are.
//
// For project admins. Nothing is kept in the browser: losing the connection
// hides the figures, and switching project remounts the view.

import { useCallback, useEffect, useRef, useState } from 'react';

import { CHANNEL_LABELS } from '../labels.ts';
import type { ProjectSummary } from '../session.ts';
import type { AnswerRow, FailureRow, Measurements, MeasurementsClient, ModelState, StepTime } from './measurementsApi.ts';

export const MEASURE_POLL_MS = 10_000;

const channels: Readonly<Record<string, string>> = { ...CHANNEL_LABELS, web: 'Web' };

const TOOLS: Readonly<Record<string, string>> = {
  search: 'Tìm kiếm',
  'search:keyword': 'Tìm · chỉ từ khóa',
  'search:hybrid': 'Tìm · từ khóa và vector',
  'search:fallback': 'Tìm · thiếu vector, lùi về từ khóa',
  get_chunk: 'Mở đoạn',
  'get_chunk:open': 'Mở đoạn',
  'get_chunk:more': 'Đọc thêm phần tiếp theo',
  status: 'Xem trạng thái',
};

const STEPS: Readonly<Record<string, string>> = {
  auth: 'Xác thực',
  queue: 'Chờ tới lượt',
  embedding: 'Tạo vector câu hỏi',
  access: 'Kiểm tra quyền',
  keyword: 'Tìm từ khóa',
  vector: 'Tìm vector',
  rerank_queue: 'Chờ xếp hạng lại',
  rerank: 'Xếp hạng lại',
  other: 'Phần còn lại',
  total: 'Tổng trên Hub',
};

const NOTES: Readonly<Record<string, string>> = {
  reranked: 'đã xếp hạng lại',
  model_loading: 'model nguội, đang nạp',
  model_failed: 'model lỗi',
  embedding_pending: 'còn đoạn chưa có vector',
  query_embedding_failed: 'không tạo được vector câu hỏi',
  rerank_busy: 'xếp hạng lại đang bận',
  rerank_partial: 'chỉ kịp xếp hạng lại một phần',
  rerank_timeout: 'xếp hạng lại quá hạn',
  rerank_failed: 'xếp hạng lại bị lỗi',
};

/** What stopped a read, for the codes a load makes. */
const FAILURES: Readonly<Record<string, string>> = {
  rate_limited: 'gọi quá nhanh hoặc quá nhiều lượt chưa xong',
  search_busy: 'Hub bận, chờ quá lâu mới tới lượt',
  search_timeout: 'tìm quá lâu nên Hub đã dừng',
};

const STATUSES: Readonly<Record<string, string>> = {
  ok: 'có đoạn khớp',
  insufficient_evidence: 'chưa đủ căn cứ',
  conflict: 'có nguồn mâu thuẫn',
  no_match: 'không có đoạn khớp',
};

const MODEL_STATE: Readonly<Record<ModelState, string>> = {
  off: 'Không dùng',
  loading: 'Nguội, đang nạp',
  ready: 'Nóng, sẵn sàng',
  failed: 'Lỗi',
};

const ERRORS: Readonly<Record<string, string>> = {
  bad_reply: 'Hub trả dữ liệu không đúng dạng nên không hiển thị.',
  network: 'Không kết nối được Hub. Không hiển thị dữ liệu khi mất kết nối.',
};

const whole = new Intl.NumberFormat('vi-VN');
const tenths = new Intl.NumberFormat('vi-VN', { minimumFractionDigits: 1, maximumFractionDigits: 1 });
const label = (labels: Readonly<Record<string, string>>, key: string) =>
  (Object.hasOwn(labels, key) ? labels[key] : undefined) ?? key;

const toolText = (row: AnswerRow) => label(TOOLS, row.mode === '' ? row.tool : `${row.tool}:${row.mode}`);
const rowKey = (row: AnswerRow) => `${row.channel}:${row.tool}:${row.mode}`;

function listed(labels: Readonly<Record<string, string>>, counts: Record<string, number>): string {
  const parts = Object.entries(counts).map(([key, n]) => `${label(labels, key)} ${whole.format(n)}`);
  return parts.length === 0 ? '—' : parts.join(', ');
}

// ---------------------------------------------------------------- parts ----

function AnswersTable({ answers }: { answers: AnswerRow[] }) {
  if (answers.length === 0) return <p data-testid="answers-empty">Chưa có lượt đọc nào được trả lời.</p>;
  return (
    <table className="documents" data-testid="answers">
      <thead>
        <tr>
          <th scope="col">Kênh</th>
          <th scope="col">Thao tác</th>
          <th scope="col">Lượt</th>
          <th scope="col">Đoạn</th>
          <th scope="col">Byte đã gửi</th>
          <th scope="col">Vector truy vấn</th>
          <th scope="col">p50 (ms)</th>
          <th scope="col">p95 (ms)</th>
          <th scope="col">Kết quả</th>
          <th scope="col">Model</th>
        </tr>
      </thead>
      <tbody>
        {answers.map((row) => {
          const total = row.steps.find((item) => item.step === 'total');
          return (
            <tr key={rowKey(row)} data-testid="answer" data-row={rowKey(row)}>
              <td>{label(channels, row.channel)}</td>
              <td>{toolText(row)}</td>
              <td data-cell="calls">{whole.format(row.calls)}</td>
              <td data-cell="passages">{whole.format(row.passages)}</td>
              <td data-cell="bytes">{whole.format(row.response_bytes)}</td>
              <td data-cell="queries">{whole.format(row.query_embeddings)}</td>
              <td data-cell="p50">{total === undefined ? '—' : tenths.format(total.p50_ms)}</td>
              <td data-cell="p95">{total === undefined ? '—' : tenths.format(total.p95_ms)}</td>
              <td data-cell="statuses">{listed(STATUSES, row.statuses)}</td>
              <td data-cell="notes">{listed(NOTES, row.notes)}</td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

function StepsTable({ steps }: { steps: StepTime[] }) {
  return (
    <table className="documents">
      <thead>
        <tr>
          <th scope="col">Bước</th>
          <th scope="col">p50 (ms)</th>
          <th scope="col">p95 (ms)</th>
          <th scope="col">Lâu nhất (ms)</th>
        </tr>
      </thead>
      <tbody>
        {steps.map((item) => (
          <tr key={item.step} data-testid="step" data-step={item.step}>
            <td>{label(STEPS, item.step)}</td>
            <td data-cell="p50">{tenths.format(item.p50_ms)}</td>
            <td data-cell="p95">{tenths.format(item.p95_ms)}</td>
            <td data-cell="max">{tenths.format(item.max_ms)}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function FailuresTable({ failures }: { failures: FailureRow[] }) {
  if (failures.length === 0) return <p data-testid="failures-empty">Không có lượt nào bị lỗi hoặc bị từ chối.</p>;
  return (
    <table className="documents" data-testid="failures">
      <thead>
        <tr>
          <th scope="col">Kênh</th>
          <th scope="col">Thao tác</th>
          <th scope="col">Mã lỗi</th>
          <th scope="col">Lượt</th>
        </tr>
      </thead>
      <tbody>
        {failures.map((row) => (
          <tr key={`${row.channel}:${row.tool}:${row.code}`} data-testid="failure" data-code={row.code}>
            <td>{label(channels, row.channel)}</td>
            <td>{label(TOOLS, row.tool)}</td>
            <td>
              <code>{row.code}</code>
              {Object.hasOwn(FAILURES, row.code) && ` · ${FAILURES[row.code] ?? ''}`}
            </td>
            <td data-cell="calls">{whole.format(row.calls)}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function Figures({ data }: { data: Measurements }) {
  return (
    <>
      <p className="muted" data-testid="measured-for">
        Đếm từ khi Hub khởi động ({whole.format(Math.floor(data.counted_seconds / 60))} phút). Thời gian tính trên tối
        đa {whole.format(data.recent)} lượt gần nhất của mỗi hàng. Hub không lưu câu hỏi, nội dung hay người hỏi.
      </p>
      <dl>
        <dt>Model embedding</dt>
        <dd data-testid="embedding-state">{MODEL_STATE[data.models.embedding]}</dd>
        <dt>Model xếp hạng lại</dt>
        <dd data-testid="reranker-state">{MODEL_STATE[data.models.reranker]}</dd>
      </dl>
      <section aria-labelledby="answers-heading">
        <h3 id="answers-heading">Lượt được trả lời</h3>
        <AnswersTable answers={data.answers} />
      </section>
      {data.answers.length > 0 && (
        <section aria-labelledby="steps-heading">
          <h3 id="steps-heading">Thời gian từng bước trên Hub</h3>
          <p className="muted">
            Hub không đo được mạng và phần việc của máy khách. Trên máy dùng Claude Code, nhật ký của{' '}
            <code>rag-mcp</code> ghi riêng thời gian mạng cho từng lượt.
          </p>
          {data.answers.map((row) => (
            <details key={rowKey(row)} data-testid="steps" data-row={rowKey(row)}>
              <summary>
                {label(channels, row.channel)} · {toolText(row)} ({whole.format(row.timed)} lượt gần nhất)
              </summary>
              <StepsTable steps={row.steps} />
            </details>
          ))}
        </section>
      )}
      <section aria-labelledby="failures-heading">
        <h3 id="failures-heading">Lượt không được trả lời</h3>
        <p className="muted">Gồm lỗi, quá hạn và lượt bị từ chối. Không tính vào thời gian ở trên.</p>
        <FailuresTable failures={data.failures} />
      </section>
    </>
  );
}

// -------------------------------------------------------------- project ----

type View = { kind: 'loading' } | { kind: 'ready'; data: Measurements } | { kind: 'failed'; code: string } | { kind: 'gone' };

interface ProjectProps {
  client: MeasurementsClient;
  projectId: string;
  pollMs: number;
  onSessionLost: () => void;
  onProjectLost: () => void;
}

function ProjectMeasurements({ client, projectId, pollMs, onSessionLost, onProjectLost }: ProjectProps) {
  const [view, setView] = useState<View>({ kind: 'loading' });
  /** The latest read asked for; replies to earlier ones are dropped. */
  const latest = useRef(0);
  const reading = useRef(false);

  /** Asks the Hub; `null` when a later read took over or the view is gone. */
  const read = useCallback(async () => {
    latest.current += 1;
    const mine = latest.current;
    reading.current = true;
    const outcome = await client.read(projectId);
    if (mine !== latest.current) return null;
    reading.current = false;
    return outcome;
  }, [client, projectId]);

  const show = useCallback((outcome: Awaited<ReturnType<typeof read>>) => {
    if (outcome === null) return;
    if (outcome.ok) {
      setView({ kind: 'ready', data: outcome.value });
    } else if (outcome.status === 401 || outcome.status === 403 || outcome.status === 404) {
      // Signed out, or no longer an admin here: drop what is shown.
      setView({ kind: 'gone' });
      if (outcome.status === 401) onSessionLost();
      else onProjectLost();
    } else {
      setView({ kind: 'failed', code: outcome.code });
    }
  }, [onSessionLost, onProjectLost]);

  useEffect(() => {
    const load = async () => {
      show(await read());
    };
    void load();
    const timer = setInterval(() => {
      if (!reading.current && document.visibilityState === 'visible') void load();
    }, pollMs);
    return () => {
      latest.current += 1;
      clearInterval(timer);
    };
  }, [read, show, pollMs]);

  if (view.kind === 'loading') return <p role="status">Đang tải số đo…</p>;
  if (view.kind === 'gone') return <p data-testid="measure-gone">Không còn quyền xem phần này.</p>;
  if (view.kind === 'failed') {
    return (
      <p role="alert" className="offline" data-testid="measure-failed">
        {Object.hasOwn(ERRORS, view.code) ? ERRORS[view.code] : `Hub chưa trả lời được (${view.code}).`}
      </p>
    );
  }
  return <Figures data={view.data} />;
}

// ---------------------------------------------------------------- page ----

export interface EvaluationPageProps {
  client: MeasurementsClient;
  /** Projects the signed-in person manages; the Hub checks again. */
  projects: ProjectSummary[];
  pollMs?: number;
  onSessionLost: () => void;
  onProjectLost: () => void;
}

export function EvaluationPage({
  client,
  projects,
  pollMs = MEASURE_POLL_MS,
  onSessionLost,
  onProjectLost,
}: EvaluationPageProps) {
  const [chosen, setChosen] = useState<string | null>(null);
  const project = projects.find((p) => p.id === chosen) ?? projects[0] ?? null;
  return (
    <section className="card" aria-labelledby="measure-heading">
      <h2 id="measure-heading">Đo lường</h2>
      {project === null ? (
        <p data-testid="measure-no-project">Chưa có project nào bạn quản trị.</p>
      ) : (
        <>
          <label>
            Project
            <select
              data-testid="measure-project"
              value={project.id}
              onChange={(event) => {
                setChosen(event.target.value);
              }}
            >
              {projects.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
            </select>
          </label>
          <ProjectMeasurements
            key={project.id}
            client={client}
            projectId={project.id}
            pollMs={pollMs}
            onSessionLost={onSessionLost}
            onProjectLost={onProjectLost}
          />
        </>
      )}
    </section>
  );
}
