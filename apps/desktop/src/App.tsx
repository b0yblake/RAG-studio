// The desktop window (L10, ADR 0012): what one machine is connected to.
// Documents, index runs, activity and permissions stay on the Hub's Web
// pages, opened in the person's browser. There is no question box and no
// chat here (PLAN 4.6).

import { useCallback, useEffect, useState } from 'react';

import type { DesktopClient, Overview, Problem } from './client.ts';
import { Connections } from './Connections.tsx';
import { Home } from './Home.tsx';
import { Settings } from './Settings.tsx';
import { Sources } from './Sources.tsx';
import { problemText } from './words.ts';

type Tab = 'home' | 'connections' | 'sources' | 'settings';

const TABS: readonly { id: Tab; label: string }[] = [
  { id: 'home', label: 'Tổng quan' },
  { id: 'connections', label: 'Kết nối AI' },
  { id: 'sources', label: 'Nguồn đồng bộ' },
  { id: 'settings', label: 'Cài đặt' },
];

/** How often the open window asks the Hub again. */
export const POLL_MS = 30_000;

export function App({ client, pollMs = POLL_MS }: { client: DesktopClient; pollMs?: number }) {
  const [tab, setTab] = useState<Tab>('home');
  const [overview, setOverview] = useState<Overview | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);

  const reload = useCallback(async () => {
    const result = await client.overview();
    if (result.ok) {
      setOverview(result.value);
      setProblem(null);
    } else {
      setProblem(result.problem);
    }
  }, [client]);

  useEffect(() => {
    let live = true;
    void client.overview().then((result) => {
      if (!live) return;
      if (result.ok) setOverview(result.value);
      else setProblem(result.problem);
    });
    return () => {
      live = false;
    };
  }, [client]);

  const move = (from: Tab, step: number) => {
    const at = TABS.findIndex((item) => item.id === from);
    const next = TABS[(at + step + TABS.length) % TABS.length];
    if (next === undefined) return;
    setTab(next.id);
    document.getElementById(`tab-${next.id}`)?.focus();
  };

  return (
    <main className="shell desktop">
      <header>
        <h1>RAG Studio</h1>
        <p className="subtitle">Kết nối của máy này tới kho kiến thức dùng chung</p>
      </header>
      <nav className="tabs" role="tablist" aria-label="Khu vực làm việc">
        {TABS.map((item) => (
          <button
            key={item.id}
            id={`tab-${item.id}`}
            type="button"
            role="tab"
            aria-selected={tab === item.id}
            aria-controls="panel"
            tabIndex={tab === item.id ? 0 : -1}
            onClick={() => {
              setTab(item.id);
            }}
            onKeyDown={(event) => {
              if (event.key === 'ArrowRight') move(item.id, 1);
              if (event.key === 'ArrowLeft') move(item.id, -1);
            }}
          >
            {item.label}
          </button>
        ))}
      </nav>
      {problem !== null && (
        <p role="alert" className="offline" data-testid="app-problem">
          {problemText(problem)}
        </p>
      )}
      <div id="panel" role="tabpanel" aria-labelledby={`tab-${tab}`}>
        {overview === null && problem === null && <p role="status">Đang đọc cài đặt…</p>}
        {overview !== null && tab === 'home' && (
          <Home
            client={client}
            overview={overview}
            pollMs={pollMs}
            onAddHub={() => {
              setTab('settings');
            }}
            onConnect={() => {
              setTab('connections');
            }}
          />
        )}
        {overview !== null && tab === 'connections' && (
          <Connections
            client={client}
            overview={overview}
            reload={reload}
            onAddHub={() => {
              setTab('settings');
            }}
          />
        )}
        {overview !== null && tab === 'sources' && (
          <Sources
            client={client}
            overview={overview}
            onAddHub={() => {
              setTab('settings');
            }}
          />
        )}
        {overview !== null && tab === 'settings' && <Settings client={client} overview={overview} reload={reload} />}
      </div>
    </main>
  );
}
