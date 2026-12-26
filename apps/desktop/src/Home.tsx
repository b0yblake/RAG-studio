// Tổng quan: is the Hub there, and what does the chosen project hold. Both
// are asked again while the window is visible; a failed question replaces
// the old answer, never keeps it on screen.

import { CHANNEL_LABELS, HubDetails, when } from '@rag-studio/ui';
import { useCallback, useEffect, useState } from 'react';

import type { Binding, DesktopClient, HubHealth, Overview, Problem, ProjectStatus } from './client.ts';
import { problemText, projectText } from './words.ts';

/** Asks now, on request, and every `pollMs` while the window is visible. */
function useAsked<T>(ask: (() => Promise<T>) | null, pollMs: number): { answer: T | null; again: () => void } {
  const [state, setState] = useState<{ ask: unknown; answer: T } | null>(null);
  const [round, setRound] = useState(0);
  useEffect(() => {
    if (ask === null) return undefined;
    let live = true;
    const run = () => {
      void ask().then((answer) => {
        if (live) setState({ ask, answer });
      });
    };
    run();
    const timer = setInterval(() => {
      if (document.visibilityState === 'visible') run();
    }, pollMs);
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, [ask, pollMs, round]);
  const again = useCallback(() => {
    setState(null);
    setRound((n) => n + 1);
  }, []);
  // An answer to an earlier question (another Hub or project) is not shown.
  return { answer: state !== null && state.ask === ask ? state.answer : null, again };
}

interface HomeProps {
  client: DesktopClient;
  overview: Overview;
  pollMs: number;
  onAddHub: () => void;
  onConnect: () => void;
}

export function Home({ client, overview, pollMs, onAddHub, onConnect }: HomeProps) {
  const [pickedHub, setPickedHub] = useState<string | null>(null);
  const hub = overview.hubs.find((known) => known.url === pickedHub) ?? overview.hubs[0];

  if (hub === undefined) {
    return (
      <section className="card" aria-labelledby="hub-heading">
        <h2 id="hub-heading">Hub</h2>
        <p data-testid="no-hub">
          Máy này chưa có Hub tin cậy. Hãy thêm địa chỉ Hub do quản trị viên cung cấp để bắt đầu.
        </p>
        <button type="button" onClick={onAddHub}>
          Thêm Hub
        </button>
      </section>
    );
  }
  return (
    <>
      <HubCard client={client} overview={overview} hub={hub.url} pollMs={pollMs} onPick={setPickedHub} />
      <ProjectCard
        key={hub.url}
        client={client}
        bindings={overview.bindings.filter((binding) => binding.hub === hub.url)}
        pollMs={pollMs}
        onConnect={onConnect}
      />
    </>
  );
}

function HubCard({
  client,
  overview,
  hub,
  pollMs,
  onPick,
}: {
  client: DesktopClient;
  overview: Overview;
  hub: string;
  pollMs: number;
  onPick: (hub: string) => void;
}) {
  const [problem, setProblem] = useState<Problem | null>(null);
  const ask = useCallback(async (): Promise<HubHealth> => {
    const result = await client.hubHealth(hub);
    return result.ok ? result.value : { kind: 'offline', problem: result.problem };
  }, [client, hub]);
  const { answer, again } = useAsked(ask, pollMs);

  const openWeb = async () => {
    const result = await client.openWeb(hub);
    setProblem(result.ok ? null : result.problem);
  };

  return (
    <section className="card" aria-labelledby="hub-heading">
      <h2 id="hub-heading">Hub</h2>
      {overview.hubs.length > 1 ? (
        <label>
          Hub đang xem
          <select
            data-testid="hub-select"
            value={hub}
            onChange={(event) => {
              onPick(event.target.value);
            }}
          >
            {overview.hubs.map((known) => (
              <option key={known.url} value={known.url}>
                {known.url}
              </option>
            ))}
          </select>
        </label>
      ) : (
        <p>
          <code data-testid="hub-url">{hub}</code>
        </p>
      )}
      <HubDetails state={answer ?? { kind: 'loading' }} />
      {answer?.kind === 'offline' && <p data-testid="hub-problem">{problemText(answer.problem)}</p>}
      <div className="actions">
        <button type="button" data-testid="open-web" onClick={() => void openWeb()}>
          Mở Web
        </button>
        <button type="button" onClick={again} disabled={answer === null}>
          Kiểm tra lại
        </button>
      </div>
      <p className="hint">Tài liệu, chỉ mục, hoạt động và quyền được quản lý trên Web, trong trình duyệt của bạn.</p>
      {problem !== null && (
        <p role="alert" className="offline">
          {problemText(problem)}
        </p>
      )}
    </section>
  );
}

function ProjectCard({
  client,
  bindings,
  pollMs,
  onConnect,
}: {
  client: DesktopClient;
  bindings: Binding[];
  pollMs: number;
  onConnect: () => void;
}) {
  const [picked, setPicked] = useState<string | null>(null);
  const binding = bindings.find((item) => item.binding_id === picked) ?? bindings[0];
  const id = binding?.binding_id;
  const ask = useCallback(
    () => (id === undefined ? Promise.reject(new Error('no binding')) : client.projectStatus(id)),
    [client, id],
  );
  const { answer, again } = useAsked(id === undefined ? null : ask, pollMs);

  if (binding === undefined) {
    return (
      <section className="card" aria-labelledby="project-heading">
        <h2 id="project-heading">Project</h2>
        <p data-testid="no-project">Máy này chưa kết nối project nào trên Hub đang xem.</p>
        <button type="button" onClick={onConnect}>
          Thêm kết nối
        </button>
      </section>
    );
  }
  return (
    <section className="card" aria-labelledby="project-heading">
      <h2 id="project-heading">Project</h2>
      <label>
        Project đang xem
        <select
          data-testid="project-select"
          value={binding.binding_id}
          onChange={(event) => {
            setPicked(event.target.value);
          }}
        >
          {bindings.map((item) => (
            <option key={item.binding_id} value={item.binding_id}>
              {projectText(item)} · {item.device_label}
            </option>
          ))}
        </select>
      </label>
      {answer === null && <p role="status">Đang đọc trạng thái chỉ mục…</p>}
      {answer !== null && !answer.ok && (
        <p role="alert" className="offline" data-testid="project-problem">
          {problemText(answer.problem)}
        </p>
      )}
      {answer?.ok === true && <IndexState status={answer.value} />}
      <dl>
        <dt>Mã project</dt>
        <dd>
          <code data-testid="project-id">{binding.project_id}</code>
        </dd>
        <dt>Kênh</dt>
        <dd>{CHANNEL_LABELS[binding.channel] ?? binding.channel}</dd>
        <dt>Quyền đọc hết hạn</dt>
        <dd>{when(binding.expires_at)}</dd>
      </dl>
      <h3>Thư mục được kết nối</h3>
      {binding.folders.length === 0 ? (
        <p className="muted">Chưa có thư mục nào dùng kết nối này.</p>
      ) : (
        <ul className="folders">
          {binding.folders.map((folder) => (
            <li key={folder.dir}>
              <code>{folder.dir}</code>
              {!folder.exists && <span className="badge">Không còn thư mục</span>}
            </li>
          ))}
        </ul>
      )}
      <button type="button" onClick={again} disabled={answer === null}>
        Đọc lại
      </button>
    </section>
  );
}

function IndexState({ status }: { status: ProjectStatus }) {
  if (status.snapshot === null) {
    return <p data-testid="index-state">Project chưa có chỉ mục nào mà kết nối này đọc được.</p>;
  }
  return (
    <dl>
      <dt>Tài liệu đọc được</dt>
      <dd data-testid="index-documents">{status.documents}</dd>
      <dt>Số đoạn</dt>
      <dd>{status.chunks}</dd>
      <dt>Chỉ mục</dt>
      <dd data-testid="index-state" className={status.fresh ? 'ready' : 'not-ready'}>
        {status.fresh ? 'Khớp bản công bố mới nhất' : 'Đang chờ cập nhật theo bản công bố mới'}
      </dd>
      <dt>Kích hoạt lúc</dt>
      <dd>{when(status.activated_at)}</dd>
    </dl>
  );
}
