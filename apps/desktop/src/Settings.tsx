// Cài đặt: the Hubs this machine trusts, what closing the window does, and
// leaving the app.

import { useState } from 'react';

import type { DesktopClient, Overview, Problem } from './client.ts';
import { HubForm } from './HubForm.tsx';
import { problemText } from './words.ts';

interface SettingsProps {
  client: DesktopClient;
  overview: Overview;
  reload: () => Promise<void>;
}

export function Settings({ client, overview, reload }: SettingsProps) {
  const [problem, setProblem] = useState<Problem | null>(null);
  const [added, setAdded] = useState<string | null>(null);

  const onForget = async (hub: string) => {
    const result = await client.forgetHub(hub);
    setProblem(result.ok ? null : result.problem);
    setAdded(null);
    await reload();
  };

  const onTray = async (on: boolean) => {
    const result = await client.setCloseToTray(on);
    setProblem(result.ok ? null : result.problem);
    await reload();
  };

  return (
    <>
      {problem !== null && (
        <p role="alert" className="offline" data-testid="settings-problem">
          {problemText(problem)}
        </p>
      )}
      <section className="card" aria-labelledby="hubs-heading">
        <h2 id="hubs-heading">Hub tin cậy</h2>
        {overview.hubs.length === 0 ? (
          <p>Chưa có Hub nào.</p>
        ) : (
          <ul className="folders" data-testid="trusted-hubs">
            {overview.hubs.map((hub) => (
              <li key={hub.url}>
                <code>{hub.url}</code>
                <span className="muted">{hub.ca_file === undefined ? 'CA của Windows' : 'CA riêng'}</span>
                <button
                  type="button"
                  aria-label={`Bỏ tin cậy ${hub.url}`}
                  onClick={() => void onForget(hub.url)}
                >
                  Bỏ tin cậy
                </button>
              </li>
            ))}
          </ul>
        )}
        {added !== null && (
          <p role="status" className="ready" data-testid="hub-added">
            Đã thêm {added}.
          </p>
        )}
        <h3>Thêm Hub</h3>
        <HubForm
          client={client}
          onTrusted={(url) => {
            setProblem(null);
            setAdded(url);
            void reload();
          }}
        />
      </section>
      <section className="card" aria-labelledby="window-heading">
        <h2 id="window-heading">Cửa sổ</h2>
        <label className="check">
          <input
            type="checkbox"
            data-testid="close-to-tray"
            checked={overview.close_to_tray}
            onChange={(event) => void onTray(event.target.checked)}
          />
          Khi đóng cửa sổ, giữ ứng dụng ở khay hệ thống
        </label>
        <p className="hint">
          Thoát ứng dụng không dừng Hub và không ngắt Claude Code: AI đọc kho qua rag-mcp.exe, không qua cửa sổ này.
        </p>
        <button type="button" data-testid="quit" onClick={() => void client.quit()}>
          Thoát ứng dụng
        </button>
      </section>
      <p className="muted">
        Phiên bản <span data-testid="app-version">{overview.version}</span>
      </p>
    </>
  );
}
