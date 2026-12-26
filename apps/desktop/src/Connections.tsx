// Kết nối AI: this machine's connections, each to one project of one Hub,
// with the folders that use it. What was checked and what was not is said
// separately: the check runs rag-mcp.exe, never Claude Code itself.

import { CHANNEL_LABELS, when } from '@rag-studio/ui';
import { useState } from 'react';

import type { Binding, DesktopClient, Overview, Problem, Result, Verified } from './client.ts';
import { Wizard } from './Wizard.tsx';
import { problemText, projectText } from './words.ts';

interface ConnectionsProps {
  client: DesktopClient;
  overview: Overview;
  reload: () => Promise<void>;
  onAddHub: () => void;
}

export function Connections({ client, overview, reload, onAddHub }: ConnectionsProps) {
  const [adding, setAdding] = useState(false);
  const [note, setNote] = useState<string | null>(null);

  if (adding) {
    return (
      <Wizard
        client={client}
        overview={overview}
        reload={reload}
        onAddHub={onAddHub}
        onClose={() => {
          setAdding(false);
          void reload();
        }}
      />
    );
  }
  return (
    <>
      <div className="actions first">
        <button
          type="button"
          data-testid="add-connection"
          onClick={() => {
            setNote(null);
            setAdding(true);
          }}
        >
          Thêm kết nối
        </button>
      </div>
      {note !== null && (
        <p role="status" className="ready" data-testid="connections-note">
          {note}
        </p>
      )}
      {overview.bindings.length === 0 && (
        <p data-testid="no-connections">Máy này chưa có kết nối nào. AI trên máy này chưa đọc được kho.</p>
      )}
      {overview.bindings.map((binding) => (
        <Connection
          key={binding.binding_id}
          client={client}
          binding={binding}
          onChanged={(text) => {
            setNote(text);
            void reload();
          }}
        />
      ))}
      <section className="card" aria-labelledby="hosts-heading">
        <h2 id="hosts-heading">Trạng thái từng AI</h2>
        <dl>
          <dt>Claude Code</dt>
          <dd data-testid="claude-state">
            {overview.claude_found
              ? 'Tìm thấy trên máy. Ứng dụng không biết Claude Code đã gọi kho hay chưa: hãy mở phiên mới và xem /mcp.'
              : 'Không tìm thấy lệnh claude. Vẫn kết nối được, bạn sẽ chạy một lệnh bằng tay.'}
          </dd>
          <dt>ChatGPT</dt>
          <dd data-testid="chatgpt-summary">Chưa hỗ trợ ở bản đầu. ChatGPT không kết nối qua máy này.</dd>
        </dl>
      </section>
    </>
  );
}

function Connection({
  client,
  binding,
  onChanged,
}: {
  client: DesktopClient;
  binding: Binding;
  onChanged: (note: string) => void;
}) {
  const [busy, setBusy] = useState(false);
  const [asking, setAsking] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [checks, setChecks] = useState<Readonly<Record<string, Result<Verified>>>>({});
  const heading = `binding-${binding.binding_id}`;

  const run = async (work: () => Promise<Problem | null>) => {
    setBusy(true);
    setProblem(await work());
    setBusy(false);
  };

  const onVerify = (dir: string) =>
    run(async () => {
      const result = await client.verifyFolder(binding.binding_id, dir);
      setChecks((known) => ({ ...known, [dir]: result }));
      return null;
    });

  const onDisconnect = (dir: string) =>
    run(async () => {
      const result = await client.disconnectFolder(binding.binding_id, dir);
      if (!result.ok) return result.problem;
      onChanged(
        result.value.binding === 'forgotten'
          ? 'Đã ngắt thư mục cuối cùng và thu hồi quyền đọc tại Hub.'
          : 'Đã ngắt kết nối thư mục.',
      );
      return null;
    });

  const onRevoke = () =>
    run(async () => {
      const result = await client.revoke(binding.binding_id);
      if (!result.ok) return result.problem;
      onChanged('Đã thu hồi quyền đọc tại Hub và xóa khỏi máy này.');
      return null;
    });

  return (
    <section className="card" aria-labelledby={heading} data-testid="connection" data-project={binding.project_id}>
      <h2 id={heading}>{projectText(binding)}</h2>
      <dl>
        <dt>Hub</dt>
        <dd>
          <code>{binding.hub}</code>
          {!binding.hub_trusted && <span className="badge">Hub chưa được tin cậy trong ứng dụng</span>}
        </dd>
        <dt>Kênh</dt>
        <dd>{CHANNEL_LABELS[binding.channel] ?? binding.channel}</dd>
        <dt>Thiết bị</dt>
        <dd>{binding.device_label}</dd>
        <dt>Quyền</dt>
        <dd>Chỉ đọc, hết hạn {when(binding.expires_at)}</dd>
      </dl>
      {binding.folders.length === 0 && <p className="muted">Chưa có thư mục nào.</p>}
      <ul className="folders">
        {binding.folders.map((folder) => (
          <li key={folder.dir} data-testid="connected-folder">
            <code>{folder.dir}</code>
            <span className="muted">tên trong Claude Code: {folder.name}</span>
            {!folder.exists && <span className="badge">Không còn thư mục</span>}
            <CheckResult result={checks[folder.dir]} />
            <div className="actions">
              <button
                type="button"
                disabled={busy || !folder.exists}
                aria-label={`Kiểm tra ${folder.dir}`}
                onClick={() => void onVerify(folder.dir)}
              >
                Kiểm tra
              </button>
              <button
                type="button"
                disabled={busy}
                aria-label={`Ngắt kết nối ${folder.dir}`}
                onClick={() => void onDisconnect(folder.dir)}
              >
                Ngắt kết nối
              </button>
            </div>
          </li>
        ))}
      </ul>
      {busy && <p role="status">Đang thực hiện…</p>}
      {problem !== null && (
        <p role="alert" className="offline" data-testid="connection-problem">
          {problemText(problem)}
        </p>
      )}
      {asking ? (
        <div role="group" aria-label="Xác nhận thu hồi">
          <p>
            Thu hồi sẽ chặn ngay mọi lần đọc qua kết nối này, kể cả phiên Claude Code đang mở. Máy khác không bị ảnh
            hưởng.
          </p>
          <div className="actions">
            <button type="button" data-testid="revoke-confirm" disabled={busy} onClick={() => void onRevoke()}>
              Thu hồi
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() => {
                setAsking(false);
              }}
            >
              Giữ lại
            </button>
          </div>
        </div>
      ) : (
        <button
          type="button"
          data-testid="revoke"
          disabled={busy}
          onClick={() => {
            setAsking(true);
          }}
        >
          Thu hồi kết nối…
        </button>
      )}
    </section>
  );
}

/** What the check through rag-mcp.exe proved, and what it did not. */
export function CheckResult({ result }: { result: Result<Verified> | undefined }) {
  if (result === undefined) {
    return (
      <span className="badge" data-testid="check-state">
        Chưa xác minh
      </span>
    );
  }
  if (!result.ok) {
    return (
      <p role="alert" className="offline" data-testid="check-state">
        {problemText(result.problem)}
      </p>
    );
  }
  const { documents, tools } = result.value;
  return (
    <p role="status" className="ready" data-testid="check-state">
      Đường đọc từ thư mục này đã chạy: đúng project, {tools.length} công cụ chỉ đọc, {documents} tài liệu đọc được.
    </p>
  );
}
