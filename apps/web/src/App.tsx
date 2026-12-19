import { useCallback, useEffect, useState } from 'react';

import { Connections } from './Connections.tsx';
import { createConnectionsClient, type ConnectionsClient } from './connectionsApi.ts';
import { fetchHubStatus, type HubStatus, type Readiness } from './hub.ts';
import { Library } from './Library.tsx';
import { createLibraryClient, type LibraryClient } from './libraryApi.ts';
import { createSessionClient, type ProjectSummary, type SessionClient } from './session.ts';
import { SessionPanel } from './SessionPanel.tsx';

type ViewState = { kind: 'loading' } | HubStatus;

const REASONS: Readonly<Record<string, string>> = {
  db_starting: 'cơ sở dữ liệu đang khởi động',
  db_unavailable: 'cơ sở dữ liệu chưa sẵn sàng',
  shutting_down: 'Hub đang dừng',
};

function readinessText(readiness: Readiness): string {
  if (readiness.status === 'ready') return 'Sẵn sàng';
  return `Chưa sẵn sàng: ${REASONS[readiness.reason] ?? readiness.reason}`;
}

export interface AppProps {
  load?: () => Promise<HubStatus>;
  session?: SessionClient;
  library?: LibraryClient;
  connections?: ConnectionsClient;
  pollMs?: number;
}

const defaultSession = createSessionClient();
const defaultLibrary = createLibraryClient();
const defaultConnections = createConnectionsClient();

type Tab = 'library' | 'connections';

const TABS: readonly { id: Tab; label: string }[] = [
  { id: 'library', label: 'Thư viện' },
  { id: 'connections', label: 'Kết nối AI' },
];

/** What a signed-in person works with: the library, or AI connections. */
function Workspace({
  projects,
  reload,
  library,
  connections,
  pollMs,
}: {
  projects: ProjectSummary[];
  reload: () => void;
  library: LibraryClient;
  connections: ConnectionsClient;
  pollMs: number | undefined;
}) {
  const [tab, setTab] = useState<Tab>('library');
  return (
    <>
      <nav className="tabs" role="tablist" aria-label="Khu vực làm việc">
        {TABS.map((item) => (
          <button
            key={item.id}
            type="button"
            role="tab"
            aria-selected={tab === item.id}
            onClick={() => {
              setTab(item.id);
            }}
          >
            {item.label}
          </button>
        ))}
      </nav>
      {tab === 'library' ? (
        <Library
          client={library}
          projects={projects}
          {...(pollMs === undefined ? {} : { pollMs })}
          onSessionLost={reload}
          onProjectLost={reload}
        />
      ) : (
        <Connections client={connections} projects={projects} onSessionLost={reload} />
      )}
    </>
  );
}

export function App({
  load = fetchHubStatus,
  session = defaultSession,
  library = defaultLibrary,
  connections = defaultConnections,
  pollMs,
}: AppProps) {
  const [state, setState] = useState<ViewState>({ kind: 'loading' });

  useEffect(() => {
    let active = true;
    void load().then((next) => {
      if (active) setState(next);
    });
    return () => {
      active = false;
    };
  }, [load]);

  const refresh = useCallback(() => {
    setState({ kind: 'loading' });
    void load().then(setState);
  }, [load]);

  return (
    <main className="shell">
      <header>
        <h1>RAG Studio</h1>
        <p className="subtitle">Quản lý kho kiến thức dùng chung trong LAN</p>
      </header>
      <section className="card" aria-labelledby="hub-heading">
        <h2 id="hub-heading">Hub</h2>
        {state.kind === 'loading' && <p role="status">Đang kiểm tra Hub…</p>}
        {state.kind === 'offline' && (
          <p role="alert" className="offline">
            Không kết nối được Hub. Không hiển thị dữ liệu khi mất kết nối.
          </p>
        )}
        {state.kind === 'online' && (
          <dl>
            <dt>Sản phẩm</dt>
            <dd>{state.build.product}</dd>
            <dt>Phiên bản</dt>
            <dd data-testid="hub-version">{state.build.version}</dd>
            <dt>API</dt>
            <dd>{state.build.api_version}</dd>
            <dt>Bản build</dt>
            <dd>{state.build.build_profile}</dd>
            <dt>Trạng thái</dt>
            <dd
              data-testid="hub-readiness"
              className={state.readiness.status === 'ready' ? 'ready' : 'not-ready'}
            >
              {readinessText(state.readiness)}
            </dd>
          </dl>
        )}
        <button type="button" onClick={refresh} disabled={state.kind === 'loading'}>
          Kiểm tra lại
        </button>
      </section>
      <SessionPanel
        client={session}
        renderSignedIn={(projects, reload) => (
          <Workspace
            projects={projects}
            reload={reload}
            library={library}
            connections={connections}
            pollMs={pollMs}
          />
        )}
      />
    </main>
  );
}
