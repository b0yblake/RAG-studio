import { HubDetails } from '@rag-studio/ui';
import { useCallback, useEffect, useState } from 'react';

import { Connections } from './Connections.tsx';
import { createConnectionsClient, type ConnectionsClient } from './connectionsApi.ts';
import { fetchHubStatus, type HubStatus } from './hub.ts';
import { createIndexClient, type IndexClient } from './indexApi.ts';
import { IndexPage } from './IndexPage.tsx';
import { Library } from './Library.tsx';
import { createLibraryClient, type LibraryClient } from './libraryApi.ts';
import { Models } from './Models.tsx';
import { createModelsClient, type ModelsClient } from './modelsApi.ts';
import { createSessionClient, type ProjectSummary, type SessionClient } from './session.ts';
import { SessionPanel } from './SessionPanel.tsx';

type ViewState = { kind: 'loading' } | HubStatus;

export interface AppProps {
  load?: () => Promise<HubStatus>;
  session?: SessionClient;
  library?: LibraryClient;
  index?: IndexClient;
  connections?: ConnectionsClient;
  models?: ModelsClient;
  pollMs?: number;
}

const defaultSession = createSessionClient();
const defaultLibrary = createLibraryClient();
const defaultIndex = createIndexClient();
const defaultConnections = createConnectionsClient();
const defaultModels = createModelsClient();

type Tab = 'library' | 'index' | 'connections' | 'models';

const TABS: readonly { id: Tab; label: string; operatorOnly?: boolean }[] = [
  { id: 'library', label: 'Thư viện' },
  { id: 'index', label: 'Chỉ mục' },
  { id: 'connections', label: 'Kết nối AI' },
  { id: 'models', label: 'Model', operatorOnly: true },
];

/** What a signed-in person works with: the library, its index, AI connections and, for Hub operators, models. */
function Workspace({
  projects,
  reload,
  operator,
  library,
  index,
  connections,
  models,
  pollMs,
}: {
  projects: ProjectSummary[];
  reload: () => void;
  operator: boolean;
  library: LibraryClient;
  index: IndexClient;
  connections: ConnectionsClient;
  models: ModelsClient;
  pollMs: number | undefined;
}) {
  const [tab, setTab] = useState<Tab>('library');
  return (
    <>
      <nav className="tabs" role="tablist" aria-label="Khu vực làm việc">
        {TABS.filter((item) => operator || item.operatorOnly !== true).map((item) => (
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
      {tab === 'library' && (
        <Library
          client={library}
          projects={projects}
          {...(pollMs === undefined ? {} : { pollMs })}
          onSessionLost={reload}
          onProjectLost={reload}
        />
      )}
      {tab === 'index' && (
        <IndexPage
          client={index}
          projects={projects}
          {...(pollMs === undefined ? {} : { pollMs })}
          onSessionLost={reload}
          onProjectLost={reload}
        />
      )}
      {tab === 'connections' && <Connections client={connections} projects={projects} onSessionLost={reload} />}
      {tab === 'models' && operator && <Models client={models} onSessionLost={reload} />}
    </>
  );
}

export function App({
  load = fetchHubStatus,
  session = defaultSession,
  library = defaultLibrary,
  index = defaultIndex,
  connections = defaultConnections,
  models = defaultModels,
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
        <HubDetails state={state} />
        <button type="button" onClick={refresh} disabled={state.kind === 'loading'}>
          Kiểm tra lại
        </button>
      </section>
      <SessionPanel
        client={session}
        renderSignedIn={(projects, reload, user) => (
          <Workspace
            projects={projects}
            reload={reload}
            operator={user.hub_operator}
            library={library}
            index={index}
            connections={connections}
            models={models}
            pollMs={pollMs}
          />
        )}
      />
    </main>
  );
}
