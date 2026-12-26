// AI connections (L05-T01, ADR 0007): pair a device for one project and one
// channel, confirm the device that claimed the code, see and revoke one's
// devices. A project admin opens or closes cloud channels for the project.
// AI clients that sign in with OAuth (L09, ADR 0003) are allowed here one by
// one; the page says what the Hub knows, never that such an AI works.
//
// The code is shown once, kept only in this page's state and dropped as
// soon as the pairing ends. The device's secret and tokens never reach the
// browser: the bridge on the device talks to the Hub itself. The command
// shown never contains the code: the bridge asks for it.
//
// A device paired here for reading gets status, search results and passages
// of its project; it does not edit, publish or administer. An Editor may
// pair a device for one other thing, sending drafts from a folder (L11,
// ADR 0013): that credential reads nothing and publishes nothing. There is
// no question box and no chat here either (PLAN 4.6).

import { type SyntheticEvent, useCallback, useEffect, useState } from 'react';

import type { Outcome } from './api.ts';
import type {
  AiClient,
  AiClients,
  Binding,
  ChannelsInfo,
  ConnectionsClient,
  IssuedPairing,
  Pairing,
  Purpose,
} from './connectionsApi.ts';
import { CHANNEL_LABELS, ROLE_LABELS, when } from './labels.ts';
import type { ProjectRole, ProjectSummary } from './session.ts';

/** How often an open pairing is checked while the page waits. */
export const PAIRING_POLL_MS = 2000;

const STATUS_LABELS: Readonly<Record<string, string>> = {
  pending: 'Chờ thiết bị nhận',
  active: 'Đang dùng',
  revoked: 'Đã thu hồi',
  expired: 'Hết hạn',
};

/** The Windows app names these two when it asks for a code. */
const PURPOSE_LABELS: Readonly<Record<Purpose, string>> = {
  read: 'Cho AI đọc',
  sync: 'Gửi nháp từ thư mục',
};

/** An AI client that is allowed is not yet one that works. */
function statusLabel({ kind, status }: Binding): string {
  if (kind === 'client' && status === 'active') return 'Đã cho phép';
  return STATUS_LABELS[status] ?? status;
}

const ERRORS: Readonly<Record<string, string>> = {
  rate_limited: 'Đã tạo quá nhiều mã. Hãy đóng mã đang mở hoặc thử lại sau ít phút.',
  channel_not_enabled: 'Project chưa mở kênh này. Quản trị project phải mở kênh trước.',
  invalid_channel: 'Kênh không hợp lệ.',
  invalid_device_label: 'Tên thiết bị cần 1–64 ký tự, không có ký tự điều khiển.',
  project_mismatch: 'Thiết bị chờ một project khác. Mã đã bị hủy; hãy tạo mã mới.',
  pairing_closed: 'Mã đã hết hạn hoặc đã bị hủy. Hãy tạo mã mới.',
  pairing_not_claimed: 'Chưa có thiết bị nào nhập mã.',
  role_required: 'Vai trò của bạn trong project không làm được việc này.',
  identity_not_linked: 'Tài khoản của bạn chưa được liên kết với máy chủ đăng nhập của tổ chức.',
  invalid_client: 'Hub không còn đăng ký AI này.',
  mcp_off: 'Hub chưa bật MCP qua HTTPS.',
  not_found: 'Không tìm thấy, hoặc bạn không còn quyền.',
  network: 'Không kết nối được Hub.',
};

function message(outcome: Outcome<unknown>): string {
  return outcome.ok ? '' : (ERRORS[outcome.code] ?? 'Hub từ chối yêu cầu.');
}

const OPEN_STATES: readonly Pairing['state'][] = ['issued', 'claimed', 'confirmed'];

// ------------------------------------------------------------- pairing ----

interface Active {
  issued: IssuedPairing;
  /** Shown while the pairing is open; dropped when it ends. */
  code: string | null;
  pairing: Pairing | null;
}

// The Hub moves a pairing forward only: issued, claimed, confirmed, then
// one of completed, cancelled or expired. Replies can land out of order (a
// poll sent before Cancel or Confirm may answer after it), so the page never
// moves a pairing back and an ended pairing stays ended.
const STEP: Record<Pairing['state'], number> = {
  issued: 0,
  claimed: 1,
  confirmed: 2,
  completed: 3,
  cancelled: 3,
  expired: 3,
};

function moveForward(current: Active | null, next: Pairing): Active | null {
  if (current === null || current.issued.id !== next.id) return current;
  const known = current.pairing?.state ?? 'issued';
  if (!OPEN_STATES.includes(known) || STEP[next.state] < STEP[known]) return current;
  const ended = !OPEN_STATES.includes(next.state);
  return { ...current, pairing: next, code: ended ? null : current.code };
}

interface PairDeviceProps {
  client: ConnectionsClient;
  projectId: string;
  role: ProjectRole;
  pollMs: number;
  onSessionLost: () => void;
  onChanged: () => void;
}

function PairDevice({ client, projectId, role, pollMs, onSessionLost, onChanged }: PairDeviceProps) {
  const [channels, setChannels] = useState<ChannelsInfo | null>(null);
  const [wanted, setWanted] = useState<Purpose>('read');
  const [channel, setChannel] = useState('internal');
  const [label, setLabel] = useState('');
  const [active, setActive] = useState<Active | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const failed = useCallback(
    (outcome: Outcome<unknown>) => {
      if (!outcome.ok && outcome.status === 401) {
        onSessionLost();
        return;
      }
      setError(message(outcome));
    },
    [onSessionLost],
  );

  useEffect(() => {
    let live = true;
    void client.channels(projectId).then((outcome) => {
      if (!live) return;
      if (outcome.ok) setChannels(outcome.value);
      else if (outcome.status === 401) onSessionLost();
    });
    return () => {
      live = false;
    };
  }, [client, projectId, onSessionLost]);

  // Devices pair for the internal channel, or for Claude cloud once the
  // project opened it. ChatGPT connects through OAuth (L09), never here.
  const offered = ['internal', ...(channels?.channels.filter((c) => c === 'claude_cloud') ?? [])];
  const picked = offered.includes(channel) ? channel : 'internal';
  // Only those who may write can let a folder of theirs send drafts.
  const canSend = role !== 'reader';
  const purpose = canSend ? wanted : 'read';

  const state = active?.pairing?.state ?? (active === null ? null : 'issued');
  const open = state !== null && OPEN_STATES.includes(state);
  const pairingId = active?.issued.id ?? null;

  // While the pairing is open, ask the Hub how it is going.
  useEffect(() => {
    if (pairingId === null || !open) return undefined;
    let live = true;
    const timer = setInterval(() => {
      void client.pairing(pairingId).then((outcome) => {
        if (!live) return;
        if (!outcome.ok) {
          if (outcome.status === 401) onSessionLost();
          return;
        }
        const next = outcome.value;
        setActive((current) => moveForward(current, next));
        if (next.state === 'completed') onChanged();
      });
    }, pollMs);
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, [client, pairingId, open, pollMs, onSessionLost, onChanged]);

  const onIssue = async (event: SyntheticEvent<HTMLFormElement>) => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    const outcome = await client.issue(projectId, purpose, purpose === 'sync' ? 'internal' : picked, label.trim());
    setBusy(false);
    if (outcome.ok) {
      setActive({ issued: outcome.value, code: outcome.value.code, pairing: null });
    } else {
      failed(outcome);
    }
  };

  const onConfirm = async () => {
    if (active === null) return;
    setBusy(true);
    setError(null);
    // The page sends the project it shows: a pairing for another project
    // is cancelled by the Hub.
    const outcome = await client.confirm(active.issued.id, projectId);
    setBusy(false);
    if (outcome.ok) {
      setActive((current) =>
        current === null || current.pairing === null
          ? current
          : moveForward(current, { ...current.pairing, state: 'confirmed' }),
      );
      onChanged();
    } else {
      failed(outcome);
      const refreshed = await client.pairing(active.issued.id);
      if (refreshed.ok) {
        setActive((current) => moveForward(current, refreshed.value));
      }
    }
  };

  const onCancel = async () => {
    if (active === null) return;
    setBusy(true);
    const outcome = await client.cancel(active.issued.id);
    setBusy(false);
    if (outcome.ok) {
      setActive((current) => moveForward(current, outcome.value));
      onChanged();
    } else {
      failed(outcome);
    }
  };

  return (
    <div data-testid="pair-device">
      <h3>Ghép thiết bị mới</h3>
      {active === null || !open ? (
        <form className="toolbar" onSubmit={(event) => void onIssue(event)}>
          {canSend && (
            <label>
              Dùng để
              <select
                data-testid="pair-purpose"
                value={purpose}
                onChange={(event) => {
                  setWanted(event.target.value === 'sync' ? 'sync' : 'read');
                }}
              >
                <option value="read">{PURPOSE_LABELS.read}</option>
                <option value="sync">{PURPOSE_LABELS.sync}</option>
              </select>
            </label>
          )}
          {purpose === 'read' && (
            <label>
              Kênh
              <select
                data-testid="pair-channel"
                value={picked}
                onChange={(event) => {
                  setChannel(event.target.value);
                }}
              >
                {offered.map((value) => (
                  <option key={value} value={value}>
                    {CHANNEL_LABELS[value] ?? value}
                  </option>
                ))}
              </select>
            </label>
          )}
          <label>
            Tên thiết bị
            <input
              data-testid="pair-label"
              value={label}
              required
              maxLength={64}
              placeholder="Laptop của B"
              onChange={(event) => {
                setLabel(event.target.value);
              }}
            />
          </label>
          <button type="submit" disabled={busy || label.trim() === ''}>
            Tạo mã ghép
          </button>
          {purpose === 'sync' && (
            <p className="muted" data-testid="pair-sync-note">
              Ứng dụng RAG Studio trên Windows gửi các file bạn chọn thành nháp của bạn trong project này. Nó không đọc
              kho và không công bố: bạn xem và công bố nháp ở Thư viện.
            </p>
          )}
        </form>
      ) : null}
      {error !== null && (
        <p role="alert" className="offline" data-testid="pair-error">
          {error}
        </p>
      )}
      {active !== null && (
        <PairingView active={active} busy={busy} onConfirm={() => void onConfirm()} onCancel={() => void onCancel()} />
      )}
    </div>
  );
}

function PairingView({
  active,
  busy,
  onConfirm,
  onCancel,
}: {
  active: Active;
  busy: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  const { issued, pairing, code } = active;
  const state = pairing?.state ?? 'issued';
  const sync = issued.purpose === 'sync';
  const where = `--hub ${issued.hub_url} --project ${issued.project_id} --device-name "${issued.device_label}"`;
  return (
    <div className="pairing" data-testid="pairing" data-state={state}>
      {code !== null && (
        <>
          <p>
            Mã ghép cho <strong>{issued.device_label}</strong> ·{' '}
            {sync ? PURPOSE_LABELS.sync : (CHANNEL_LABELS[issued.channel] ?? issued.channel)} · hết hạn{' '}
            {when(issued.expires_at)}
          </p>
          <p>
            <output className="code" data-testid="pairing-code">
              {code}
            </output>
          </p>
          <p>
            {sync
              ? 'Trong ứng dụng RAG Studio trên máy có thư mục, mở Nguồn đồng bộ, dán dòng dưới đây rồi nhập mã. Địa chỉ Hub: '
              : 'Trên máy dùng AI, chạy lệnh dưới đây rồi nhập mã khi bridge hỏi. Không đưa mã vào dòng lệnh. Địa chỉ Hub: '}
            <code data-testid="pairing-hub">{issued.hub_url}</code>
          </p>
          <pre className="excerpt" data-testid="pairing-command">
            {sync ? where : `rag-bridge pair ${where}`}
          </pre>
        </>
      )}
      {state === 'issued' && <p role="status">Đang chờ thiết bị nhập mã…</p>}
      {state === 'claimed' && pairing !== null && (
        <div role="status" data-testid="pairing-claimed">
          <p>
            Thiết bị <strong data-testid="claimed-name">{pairing.device_name ?? '—'}</strong> từ địa chỉ{' '}
            <code data-testid="claimed-peer">{pairing.claim_peer ?? '—'}</code> đã nhập mã. Chỉ xác nhận nếu đúng là
            thiết bị của bạn.
          </p>
        </div>
      )}
      {state === 'confirmed' && <p role="status">Đã xác nhận. Đang chờ thiết bị nhận thông tin xác thực…</p>}
      {state === 'completed' && (
        <p role="status" className="ready" data-testid="pairing-done">
          Đã kết nối thiết bị {issued.device_label}.
        </p>
      )}
      {state === 'expired' && (
        <p role="status" className="offline" data-testid="pairing-ended">
          Mã đã hết hạn. Hãy tạo mã mới.
        </p>
      )}
      {state === 'cancelled' && (
        <p role="status" className="offline" data-testid="pairing-ended">
          Đã hủy ghép thiết bị.
        </p>
      )}
      <div className="actions">
        {state === 'claimed' && (
          <button type="button" onClick={onConfirm} disabled={busy}>
            Xác nhận thiết bị
          </button>
        )}
        {OPEN_STATES.includes(state) && (
          <button type="button" onClick={onCancel} disabled={busy}>
            Hủy ghép
          </button>
        )}
      </div>
    </div>
  );
}

// ---------------------------------------------------------- AI clients ----

/** What the Hub itself has seen of a client. It cannot tell whether the AI answers well. */
function clientState({ label, permission }: AiClient): string {
  if (permission === null) return 'Chưa cho phép';
  if (permission.status === 'expired') return 'Quyền đã hết hạn';
  if (permission.last_used_at === null) return `Đã cho phép, Hub chưa nhận yêu cầu nào từ ${label}`;
  return `Đã cho phép, yêu cầu gần nhất ${when(permission.last_used_at)}`;
}

function AllowClients({
  client,
  projectId,
  version,
  onSessionLost,
  onChanged,
}: {
  client: ConnectionsClient;
  projectId: string;
  version: number;
  onSessionLost: () => void;
  onChanged: () => void;
}) {
  const [info, setInfo] = useState<AiClients | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let live = true;
    void client.aiClients(projectId).then((outcome) => {
      if (!live) return;
      if (outcome.ok) setInfo(outcome.value);
      else if (outcome.status === 401) onSessionLost();
    });
    return () => {
      live = false;
    };
  }, [client, projectId, version, onSessionLost]);

  if (info === null) return null;

  const onAllow = async (id: string) => {
    setBusy(true);
    setError(null);
    const outcome = await client.allowClient(projectId, id);
    setBusy(false);
    if (!outcome.ok) {
      if (outcome.status === 401) onSessionLost();
      setError(message(outcome));
    }
    onChanged();
  };

  return (
    <div data-testid="ai-clients">
      <h3>AI đăng nhập qua HTTPS</h3>
      {!info.enabled ? (
        <p className="muted" data-testid="ai-clients-off">
          Hub chưa bật MCP qua HTTPS, nên ChatGPT chưa dùng được kho này. Claude Code vẫn dùng thiết bị ghép ở trên.
        </p>
      ) : (
        <>
          <p className="muted">
            Dành cho AI chạy trên cloud, như ChatGPT. AI đọc với đúng quyền của bạn và chỉ thấy tài liệu được chia sẻ cho
            kênh của nó. Nội dung nó đọc sẽ rời mạng LAN. Cho phép ở đây chưa có nghĩa là AI đã kết nối được: hãy hỏi thử
            trong AI và kiểm tra nguồn nó dẫn.
          </p>
          <p>
            Địa chỉ MCP của project: <code data-testid="mcp-url">{info.mcp_url ?? '—'}</code>
          </p>
          {!info.identity_linked && (
            <p role="status" className="offline" data-testid="identity-missing">
              Tài khoản của bạn chưa được liên kết với máy chủ đăng nhập của tổ chức. Hãy nhờ người vận hành Hub liên kết
              trước khi cho phép AI.
            </p>
          )}
          <table className="documents">
            <thead>
              <tr>
                <th>AI</th>
                <th>Kênh của project</th>
                <th>Trạng thái trên Hub</th>
                <th>Hết hạn</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {info.clients.map((ai) => (
                <tr key={ai.id} data-testid="ai-client" data-channel={ai.channel}>
                  <td>{ai.label}</td>
                  <td>{ai.channel_open ? 'Đang mở' : 'Chưa mở'}</td>
                  <td data-testid="ai-client-state">{clientState(ai)}</td>
                  <td>{when(ai.permission?.expires_at ?? null)}</td>
                  <td className="row-actions">
                    <button
                      type="button"
                      disabled={busy || !ai.channel_open || !info.identity_linked}
                      onClick={() => void onAllow(ai.id)}
                    >
                      {ai.permission === null ? `Cho phép ${ai.label}` : `Gia hạn ${ai.label}`}
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </>
      )}
      {error !== null && (
        <p role="alert" className="offline" data-testid="ai-clients-error">
          {error}
        </p>
      )}
    </div>
  );
}

// ------------------------------------------------------------- devices ----

function DeviceList({
  client,
  version,
  onSessionLost,
  onRevoked,
}: {
  client: ConnectionsClient;
  version: number;
  onSessionLost: () => void;
  onRevoked: () => void;
}) {
  const [list, setList] = useState<Outcome<Binding[]> | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    void client.bindings().then((outcome) => {
      if (!live) return;
      if (!outcome.ok && outcome.status === 401) onSessionLost();
      setList(outcome);
    });
    return () => {
      live = false;
    };
  }, [client, version, onSessionLost]);

  const onRevoke = async (id: string) => {
    setBusy(id);
    setError(null);
    const outcome = await client.revoke(id);
    setBusy(null);
    if (!outcome.ok) {
      if (outcome.status === 401) onSessionLost();
      setError(message(outcome));
    }
    onRevoked();
  };

  return (
    <div data-testid="device-list">
      <h3>Thiết bị và AI đã cấp quyền</h3>
      {list === null && <p role="status">Đang tải…</p>}
      {list !== null && !list.ok && (
        <p role="alert" className="offline">
          {message(list)}
        </p>
      )}
      {list?.ok === true && list.value.length === 0 && <p data-testid="device-empty">Chưa có thiết bị hay AI nào.</p>}
      {list?.ok === true && list.value.length > 0 && (
        <table className="documents">
          <thead>
            <tr>
              <th>Thiết bị hoặc AI</th>
              <th>Project</th>
              <th>Dùng để</th>
              <th>Kênh</th>
              <th>Trạng thái</th>
              <th>Dùng gần nhất</th>
              <th>Hết hạn</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {list.value.map((binding) => (
              <tr key={binding.id} data-testid="device-row" data-status={binding.status}>
                <td>
                  {binding.device_label}
                  {binding.kind === 'client' && <span className="muted"> · đăng nhập qua HTTPS</span>}
                  {binding.device_name !== null && binding.device_name !== binding.device_label && (
                    <span className="muted"> · {binding.device_name}</span>
                  )}
                </td>
                <td>{binding.project_name ?? <span className="muted">(không còn quyền)</span>}</td>
                <td data-testid="device-purpose">{PURPOSE_LABELS[binding.purpose]}</td>
                <td>{binding.purpose === 'sync' ? '—' : (CHANNEL_LABELS[binding.channel] ?? binding.channel)}</td>
                <td>{statusLabel(binding)}</td>
                <td>{when(binding.last_used_at)}</td>
                <td>{when(binding.expires_at)}</td>
                <td className="row-actions">
                  {(binding.status === 'active' || binding.status === 'pending') && (
                    <button type="button" disabled={busy !== null} onClick={() => void onRevoke(binding.id)}>
                      Thu hồi
                    </button>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {error !== null && (
        <p role="alert" className="offline">
          {error}
        </p>
      )}
    </div>
  );
}

// ------------------------------------------------------------ channels ----

function ProjectChannels({
  client,
  projectId,
  onSessionLost,
  onSaved,
}: {
  client: ConnectionsClient;
  projectId: string;
  onSessionLost: () => void;
  onSaved: () => void;
}) {
  const [info, setInfo] = useState<ChannelsInfo | null>(null);
  const [picked, setPicked] = useState<string[]>([]);
  const [note, setNote] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let live = true;
    void client.channels(projectId).then((outcome) => {
      if (!live) return;
      if (outcome.ok) {
        setInfo(outcome.value);
        setPicked(outcome.value.channels);
      } else if (outcome.status === 401) {
        onSessionLost();
      }
    });
    return () => {
      live = false;
    };
  }, [client, projectId, onSessionLost]);

  if (info === null) return null;

  const onSave = async (event: SyntheticEvent<HTMLFormElement>) => {
    event.preventDefault();
    setBusy(true);
    setNote(null);
    const outcome = await client.setChannels(projectId, picked);
    setBusy(false);
    if (outcome.ok) {
      setInfo(outcome.value);
      setPicked(outcome.value.channels);
      setNote('Đã lưu.');
      onSaved();
    } else {
      if (outcome.status === 401) onSessionLost();
      setNote(message(outcome));
    }
  };

  return (
    <form data-testid="project-channels" onSubmit={(event) => void onSave(event)}>
      <h3>Kênh cloud của project</h3>
      <p className="muted">
        Mặc định chỉ nội bộ. Mở một kênh cloud chưa chia sẻ tài liệu nào: AI qua kênh đó chỉ thấy tài liệu được chia sẻ
        riêng với kênh.
      </p>
      {info.available.map((channel) => (
        <label key={channel} className="check">
          <input
            type="checkbox"
            checked={picked.includes(channel)}
            onChange={(event) => {
              const on = event.target.checked;
              setPicked((current) => (on ? [...current, channel] : current.filter((c) => c !== channel)));
            }}
          />
          {CHANNEL_LABELS[channel] ?? channel}
        </label>
      ))}
      <button type="submit" disabled={busy}>
        Lưu kênh
      </button>
      {note !== null && (
        <p role="status" data-testid="channels-note">
          {note}
        </p>
      )}
    </form>
  );
}

// ---------------------------------------------------------------- page ----

export interface ConnectionsProps {
  client: ConnectionsClient;
  projects: ProjectSummary[];
  pollMs?: number;
  /** The Hub answered 401: the session ended. */
  onSessionLost: () => void;
}

export function Connections({ client, projects, pollMs = PAIRING_POLL_MS, onSessionLost }: ConnectionsProps) {
  const [chosen, setChosen] = useState<string | null>(null);
  const [version, setVersion] = useState(0);
  const stillThere = chosen !== null && projects.some((project) => project.id === chosen);
  const project = projects.find((p) => p.id === (stillThere ? chosen : projects[0]?.id)) ?? null;
  const changed = useCallback(() => {
    setVersion((n) => n + 1);
  }, []);

  return (
    <section className="card" aria-labelledby="connections-heading">
      <h2 id="connections-heading">Kết nối AI</h2>
      <p className="muted">
        Ghép một thiết bị (bridge trên máy dùng AI) với một project. Thiết bị chỉ đọc trạng thái, kết quả tìm và trích
        đoạn của project đó; không sửa, không công bố, không quản trị. Mỗi thiết bị có thông tin xác thực riêng và thu
        hồi được riêng. Cho AI đọc không có nghĩa là gửi file trên máy lên Hub: việc đó cần một mã khác.
      </p>
      {project === null ? (
        <p data-testid="connections-no-project">Chưa có project nào được cấp quyền.</p>
      ) : (
        <>
          <label>
            Project
            <select
              data-testid="connections-project"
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
          <PairDevice
            key={`pair-${project.id}`}
            client={client}
            projectId={project.id}
            role={project.role}
            pollMs={pollMs}
            onSessionLost={onSessionLost}
            onChanged={changed}
          />
          <AllowClients
            key={`clients-${project.id}`}
            client={client}
            projectId={project.id}
            version={version}
            onSessionLost={onSessionLost}
            onChanged={changed}
          />
          {project.role === 'project_admin' && (
            <ProjectChannels
              key={`channels-${project.id}`}
              client={client}
              projectId={project.id}
              onSessionLost={onSessionLost}
              onSaved={changed}
            />
          )}
        </>
      )}
      <DeviceList client={client} version={version} onSessionLost={onSessionLost} onRevoked={changed} />
    </section>
  );
}
