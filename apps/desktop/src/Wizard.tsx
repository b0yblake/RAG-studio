// Adding a connection, step by step: Hub, AI, project, folder. Nothing is
// looked for or listed on this machine: the person names the one folder.
// ChatGPT needs no folder and no key here; its step only says what is
// missing.

import { CHANNEL_LABELS } from '@rag-studio/ui';
import { type ReactNode, type SyntheticEvent, useEffect, useRef, useState } from 'react';

import { CheckResult } from './Connections.tsx';
import type {
  Binding,
  ChatGptState,
  Connected,
  DesktopClient,
  Overview,
  PairState,
  Preview,
  Problem,
  Result,
  Verified,
} from './client.ts';
import { problemText, projectText, readPairCommand } from './words.ts';

const CLAUDE_CHANNEL = 'claude_cloud';
const DEFAULT_NAME = 'rag-studio';
/** How often the window asks whether the person confirmed the device. */
export const PAIR_POLL_MS = 1000;

type Step = 'hub' | 'ai' | 'project' | 'folder' | 'done' | 'chatgpt';

const ORDER: readonly Step[] = ['hub', 'ai', 'project', 'folder', 'done'];

interface WizardProps {
  client: DesktopClient;
  overview: Overview;
  reload: () => Promise<void>;
  onAddHub: () => void;
  onClose: () => void;
}

export function Wizard({ client, overview, reload, onAddHub, onClose }: WizardProps) {
  const [step, setStep] = useState<Step>('hub');
  const [hub, setHub] = useState(overview.hubs[0]?.url ?? '');
  const [bindingId, setBindingId] = useState<string | null>(null);
  const [connected, setConnected] = useState<Connected | null>(null);
  const binding = overview.bindings.find((item) => item.binding_id === bindingId);

  return (
    <section className="card" aria-labelledby="wizard-heading" data-testid="wizard" data-step={step}>
      {step === 'hub' && (
        <StepFrame step={step} title="Chọn Hub">
          {overview.hubs.length === 0 ? (
            <>
              <p>Chưa có Hub tin cậy nào. Hãy thêm Hub trước.</p>
              <button type="button" onClick={onAddHub}>
                Thêm Hub
              </button>
            </>
          ) : (
            <fieldset>
              <legend>Hub giữ kho kiến thức</legend>
              {overview.hubs.map((known) => (
                <label className="check" key={known.url}>
                  <input
                    type="radio"
                    name="hub"
                    value={known.url}
                    checked={hub === known.url}
                    onChange={() => {
                      setHub(known.url);
                    }}
                  />
                  {known.url}
                </label>
              ))}
            </fieldset>
          )}
          <Actions
            onClose={onClose}
            next={
              hub === ''
                ? undefined
                : () => {
                    setStep('ai');
                  }
            }
          />
        </StepFrame>
      )}
      {step === 'ai' && <PickAi onClose={onClose} onPick={(ai) => { setStep(ai === 'claude' ? 'project' : 'chatgpt'); }} />}
      {step === 'project' && (
        <PickProject
          client={client}
          hub={hub}
          computer={overview.computer ?? ''}
          known={overview.bindings.filter((item) => item.hub === hub && item.channel === CLAUDE_CHANNEL)}
          onClose={onClose}
          onReady={async (id) => {
            await reload();
            setBindingId(id);
            setStep('folder');
          }}
        />
      )}
      {step === 'folder' && binding !== undefined && (
        <PickFolder
          client={client}
          binding={binding}
          onClose={onClose}
          onConnected={(done) => {
            setConnected(done);
            setStep('done');
            void reload();
          }}
        />
      )}
      {(step === 'folder' || step === 'done') && binding === undefined && (
        <>
          <Alert problem={{ code: 'pair_again', message: '' }} />
          <Actions onClose={onClose} />
        </>
      )}
      {step === 'done' && binding !== undefined && connected !== null && (
        <Finish client={client} binding={binding} connected={connected} onClose={onClose} />
      )}
      {step === 'chatgpt' && <ChatGpt client={client} hub={hub} onClose={onClose} />}
    </section>
  );
}

/** A step moves the keyboard to its heading, so a reader hears it. */
function StepFrame({ step, title, children }: { step: Step; title: string; children: ReactNode }) {
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    heading.current?.focus();
  }, []);
  const at = ORDER.indexOf(step);
  return (
    <>
      <h2 id="wizard-heading" ref={heading} tabIndex={-1}>
        {at >= 0 && `Bước ${String(at + 1)}/${String(ORDER.length)} · `}
        {title}
      </h2>
      {children}
    </>
  );
}

function Actions({
  onClose,
  next,
  nextLabel = 'Tiếp tục',
  closeLabel = 'Đóng',
}: {
  onClose: () => void;
  next?: (() => void) | undefined;
  nextLabel?: string;
  closeLabel?: string;
}) {
  return (
    <div className="actions">
      {next !== undefined && (
        <button type="button" data-testid="wizard-next" onClick={next}>
          {nextLabel}
        </button>
      )}
      <button type="button" data-testid="wizard-close" onClick={onClose}>
        {closeLabel}
      </button>
    </div>
  );
}

function Alert({ problem }: { problem: Problem | null }) {
  if (problem === null) return null;
  return (
    <p role="alert" className="offline" data-testid="wizard-problem">
      {problemText(problem)}
    </p>
  );
}

function PickAi({ onPick, onClose }: { onPick: (ai: 'claude' | 'chatgpt') => void; onClose: () => void }) {
  const [ai, setAi] = useState<'claude' | 'chatgpt'>('claude');
  return (
    <StepFrame step="ai" title="Chọn AI">
      <fieldset>
        <legend>AI sẽ đọc kho</legend>
        <label className="check">
          <input type="radio" name="ai" value="claude" checked={ai === 'claude'} onChange={() => { setAi('claude'); }} />
          Claude Code trên máy này
        </label>
        <label className="check">
          <input type="radio" name="ai" value="chatgpt" checked={ai === 'chatgpt'} onChange={() => { setAi('chatgpt'); }} />
          ChatGPT (chưa hỗ trợ ở bản đầu)
        </label>
      </fieldset>
      <p className="hint">
        Đoạn trích AI đọc sẽ rời mạng LAN để tới mô hình của nhà cung cấp. Chỉ tài liệu được chia sẻ cho kênh đó mới đọc
        được.
      </p>
      <Actions onClose={onClose} next={() => { onPick(ai); }} />
    </StepFrame>
  );
}

// ------------------------------------------------------------- project ----

function PickProject({
  client,
  hub,
  computer,
  known,
  onReady,
  onClose,
}: {
  client: DesktopClient;
  hub: string;
  computer: string;
  known: Binding[];
  onReady: (bindingId: string) => Promise<void>;
  onClose: () => void;
}) {
  const [choice, setChoice] = useState<string | null>(known[0]?.binding_id ?? null);
  return (
    <StepFrame step="project" title="Chọn project">
      {known.length > 0 && (
        <fieldset>
          <legend>Máy này đã đọc được</legend>
          {known.map((item) => (
            <label className="check" key={item.binding_id}>
              <input
                type="radio"
                name="project"
                value={item.binding_id}
                checked={choice === item.binding_id}
                onChange={() => {
                  setChoice(item.binding_id);
                }}
              />
              {projectText(item)}
            </label>
          ))}
          <label className="check">
            <input
              type="radio"
              name="project"
              value="new"
              data-testid="project-new"
              checked={choice === null}
              onChange={() => {
                setChoice(null);
              }}
            />
            Project khác, ghép bằng mã
          </label>
        </fieldset>
      )}
      {choice === null ? (
        <PairNew client={client} hub={hub} computer={computer} onReady={onReady} onClose={onClose} />
      ) : (
        <Actions onClose={onClose} next={() => void onReady(choice)} />
      )}
    </StepFrame>
  );
}

function PairNew({
  client,
  hub,
  computer,
  onReady,
  onClose,
}: {
  client: DesktopClient;
  hub: string;
  computer: string;
  onReady: (bindingId: string) => Promise<void>;
  onClose: () => void;
}) {
  const [projectId, setProjectId] = useState('');
  const [device, setDevice] = useState(computer);
  const [code, setCode] = useState('');
  const [pasted, setPasted] = useState('');
  const [pair, setPair] = useState<PairState>({ state: 'idle' });
  const [problem, setProblem] = useState<Problem | null>(null);
  const waiting = pair.state === 'claiming' || pair.state === 'waiting';
  const open = useRef(false);
  const ready = useRef(onReady);
  useEffect(() => {
    ready.current = onReady;
  }, [onReady]);

  useEffect(() => {
    if (!waiting) return undefined;
    let live = true;
    const timer = setInterval(() => {
      void client.pairState().then((result) => {
        if (!live) return;
        if (!result.ok) {
          setProblem(result.problem);
          return;
        }
        const next = result.value;
        setPair(next);
        if (next.state === 'failed') setProblem(next.problem);
        if (next.state === 'done') {
          live = false;
          open.current = false;
          void client.cancelPairing();
          void ready.current(next.binding_id);
        }
      });
    }, PAIR_POLL_MS);
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, [client, waiting]);

  // Leaving the step while the Hub waits gives the pairing up.
  useEffect(() => {
    open.current = waiting;
  }, [waiting]);
  useEffect(
    () => () => {
      if (open.current) void client.cancelPairing();
    },
    [client],
  );

  const onPaste = (text: string) => {
    setPasted(text);
    const found = readPairCommand(text);
    if (found.project !== undefined) setProjectId(found.project);
    if (found.device !== undefined && found.device !== '') setDevice(found.device);
    setProblem(
      found.hub !== undefined && found.hub !== hub
        ? { code: 'other_hub', message: `Lệnh này dành cho ${found.hub}, không phải ${hub}.` }
        : null,
    );
  };

  const onStart = async (event: SyntheticEvent<HTMLFormElement>) => {
    event.preventDefault();
    setProblem(null);
    const result = await client.startPairing(hub, projectId, device, code);
    setCode('');
    if (result.ok) setPair({ state: 'claiming' });
    else setProblem(result.problem);
  };

  const onCancel = async () => {
    await client.cancelPairing();
    setPair({ state: 'idle' });
  };

  const openWeb = async () => {
    const result = await client.openWeb(hub);
    if (!result.ok) setProblem(result.problem);
  };

  if (waiting) {
    return (
      <div data-testid="pair-waiting">
        <p role="status">
          {pair.state === 'waiting' ? (
            <>
              Hub đã nhận mã của <strong>{pair.device_label}</strong> trên kênh{' '}
              {CHANNEL_LABELS[pair.channel] ?? pair.channel}. Hãy bấm <strong>Xác nhận thiết bị</strong> trên trang Web.
            </>
          ) : (
            'Đang gửi mã tới Hub…'
          )}
        </p>
        <Actions onClose={() => void onCancel()} closeLabel="Hủy ghép" />
      </div>
    );
  }
  return (
    <>
      <ol>
        <li>
          Mở Web, vào <strong>Kết nối AI</strong>, chọn project và kênh <strong>Claude cloud</strong>, rồi bấm{' '}
          <strong>Tạo mã ghép</strong>.{' '}
          <button type="button" onClick={() => void openWeb()}>
            Mở Web
          </button>
        </li>
        <li>Dán lệnh hiện trên trang vào ô đầu, hoặc tự điền mã project và tên thiết bị.</li>
        <li>Nhập mã ghép. Mã chỉ dùng một lần.</li>
      </ol>
      <form onSubmit={(event) => void onStart(event)}>
        <label className="wide">
          Lệnh trên trang Web (không bắt buộc)
          <input
            data-testid="pair-paste"
            value={pasted}
            maxLength={1000}
            spellCheck={false}
            placeholder="rag-bridge pair --hub … --project …"
            onChange={(event) => {
              onPaste(event.target.value);
            }}
          />
        </label>
        <label className="wide">
          Mã project
          <input
            data-testid="pair-project"
            value={projectId}
            required
            maxLength={64}
            spellCheck={false}
            onChange={(event) => {
              setProjectId(event.target.value);
            }}
          />
        </label>
        <label>
          Tên máy này
          <input
            data-testid="pair-device"
            value={device}
            required
            maxLength={64}
            onChange={(event) => {
              setDevice(event.target.value);
            }}
          />
        </label>
        <label>
          Mã ghép
          <input
            data-testid="pair-code"
            value={code}
            required
            maxLength={64}
            autoComplete="off"
            spellCheck={false}
            onChange={(event) => {
              setCode(event.target.value);
            }}
          />
        </label>
        <Alert problem={problem} />
        <div className="actions">
          <button
            type="submit"
            data-testid="pair-start"
            disabled={projectId.trim() === '' || device.trim() === '' || code.trim() === ''}
          >
            Ghép máy này
          </button>
          <button type="button" data-testid="wizard-close" onClick={onClose}>
            Đóng
          </button>
        </div>
      </form>
    </>
  );
}

// -------------------------------------------------------------- folder ----

function PickFolder({
  client,
  binding,
  onConnected,
  onClose,
}: {
  client: DesktopClient;
  binding: Binding;
  onConnected: (done: Connected) => void;
  onClose: () => void;
}) {
  const [dir, setDir] = useState('');
  const [name, setName] = useState(DEFAULT_NAME);
  const [preview, setPreview] = useState<Preview | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [busy, setBusy] = useState(false);

  const edited = () => {
    setPreview(null);
    setProblem(null);
  };

  const onPick = async () => {
    const result = await client.pickFolder();
    if (!result.ok) setProblem(result.problem);
    else if (result.value !== null) {
      edited();
      setDir(result.value);
    }
  };

  const onPreview = async (event: SyntheticEvent<HTMLFormElement>) => {
    event.preventDefault();
    edited();
    const result = await client.previewFolder(binding.binding_id, dir, name);
    if (result.ok) setPreview(result.value);
    else setProblem(result.problem);
  };

  const onConnect = async () => {
    if (preview === null) return;
    setBusy(true);
    setProblem(null);
    const result = await client.connectFolder(binding.binding_id, preview.dir, name);
    setBusy(false);
    if (result.ok) onConnected(result.value);
    else setProblem(result.problem);
  };

  return (
    <StepFrame step="folder" title="Chọn thư mục">
      <p>
        Claude Code mở trong thư mục này sẽ đọc project <strong data-testid="folder-project">{projectText(binding)}</strong>.
        Ứng dụng không đọc, không liệt kê và không gửi file nào trong thư mục.
      </p>
      <form onSubmit={(event) => void onPreview(event)}>
        <label className="wide">
          Thư mục
          <input
            data-testid="folder-dir"
            value={dir}
            required
            maxLength={1000}
            spellCheck={false}
            placeholder="D:\work\payment-service"
            onChange={(event) => {
              edited();
              setDir(event.target.value);
            }}
          />
        </label>
        <label>
          Tên trong Claude Code
          <input
            data-testid="folder-name"
            value={name}
            required
            maxLength={64}
            spellCheck={false}
            onChange={(event) => {
              edited();
              setName(event.target.value);
            }}
          />
        </label>
        <div className="actions">
          <button type="button" onClick={() => void onPick()} disabled={busy}>
            Chọn thư mục…
          </button>
          <button type="submit" data-testid="folder-preview" disabled={busy || dir.trim() === '' || name.trim() === ''}>
            Xem trước
          </button>
          <button type="button" data-testid="wizard-close" onClick={onClose} disabled={busy}>
            Đóng
          </button>
        </div>
      </form>
      <Alert problem={problem} />
      {preview !== null && (
        <div className="found" data-testid="preview">
          <dl>
            <dt>Thư mục</dt>
            <dd>
              <code data-testid="preview-dir">{preview.dir}</code>
            </dd>
            <dt>Project</dt>
            <dd>
              <code data-testid="preview-project">{preview.project_id}</code>
            </dd>
            <dt>Phạm vi</dt>
            <dd>Chỉ hồ sơ Claude Code của bạn, chỉ thư mục này. Không ghi gì vào thư mục.</dd>
          </dl>
          <p>{preview.claude === null ? 'Không tìm thấy lệnh claude. Bạn sẽ tự chạy lệnh:' : 'Lệnh sẽ chạy:'}</p>
          <pre className="excerpt" data-testid="preview-command">
            {preview.command_line}
          </pre>
          <button
            type="button"
            data-testid="folder-connect"
            onClick={() => void onConnect()}
            disabled={busy || !preview.exe_exists}
          >
            {preview.claude === null ? 'Cho phép thư mục này' : 'Kết nối'}
          </button>
          {!preview.exe_exists && <Alert problem={{ code: 'mcp_exe_missing', message: '' }} />}
        </div>
      )}
      {busy && <p role="status">Đang kết nối…</p>}
    </StepFrame>
  );
}

function Finish({
  client,
  binding,
  connected,
  onClose,
}: {
  client: DesktopClient;
  binding: Binding;
  connected: Connected;
  onClose: () => void;
}) {
  const [check, setCheck] = useState<Result<Verified> | null>(null);
  const { binding_id: id } = binding;
  const { dir } = connected;
  useEffect(() => {
    let live = true;
    void client.verifyFolder(id, dir).then((result) => {
      if (live) setCheck(result);
    });
    return () => {
      live = false;
    };
  }, [client, id, dir]);

  return (
    <StepFrame step="done" title="Xác minh">
      <p>
        <code>{dir}</code> → <strong>{projectText(binding)}</strong>
      </p>
      {connected.status === 'folder_approved' && connected.command_line !== undefined && (
        <>
          <p>Thư mục đã được cho phép. Hãy chạy lệnh sau trong thư mục đó để đăng ký với Claude Code:</p>
          <pre className="excerpt" data-testid="manual-command">
            {connected.command_line}
          </pre>
        </>
      )}
      {check === null ? <p role="status">Đang hỏi Hub qua rag-mcp.exe…</p> : <CheckResult result={check} />}
      <p data-testid="claude-unverified">
        Claude Code: <strong>chưa xác minh</strong>. Mở một phiên Claude Code mới trong thư mục và chạy <code>/mcp</code>{' '}
        để thấy kết nối.
      </p>
      <Actions onClose={onClose} closeLabel="Xong" />
    </StepFrame>
  );
}

// ------------------------------------------------------------- ChatGPT ----

const CONDITIONS: readonly string[] = [
  'Người chịu trách nhiệm dữ liệu đồng ý cho nội dung project đi tới ChatGPT.',
  'Workspace ChatGPT cho phép dùng custom MCP.',
  'Tổ chức có quyền dùng tunnel trên OpenAI Platform.',
  'Một máy trong LAN chạy tunnel tới Hub và được phép kết nối Internet.',
  'Máy chủ đăng nhập của tổ chức truy cập được từ trình duyệt và từ OpenAI.',
  'Hub đã bật MCP qua HTTPS và project đã mở kênh ChatGPT.',
];

function ChatGpt({ client, hub, onClose }: { client: DesktopClient; hub: string; onClose: () => void }) {
  const [projectId, setProjectId] = useState('');
  const [answer, setAnswer] = useState<ChatGptState | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);

  const onAsk = async (event: SyntheticEvent<HTMLFormElement>) => {
    event.preventDefault();
    setAnswer(null);
    setProblem(null);
    const result = await client.chatgptState(hub, projectId);
    if (result.ok) setAnswer(result.value);
    else setProblem(result.problem);
  };

  return (
    <StepFrame step="chatgpt" title="ChatGPT">
      <p>
        <span className="badge" data-testid="chatgpt-state">
          Chưa hỗ trợ ở bản đầu, chưa xác minh
        </span>
      </p>
      <p>
        ChatGPT chạy trên cloud và tự đăng nhập tới Hub qua đường riêng do quản trị viên dựng. Nó không dùng máy này,
        không cần thư mục và không cần API key. Quản trị viên phải có đủ các điều kiện sau:
      </p>
      <ol data-testid="chatgpt-conditions">
        {CONDITIONS.map((text) => (
          <li key={text}>{text}</li>
        ))}
      </ol>
      <form onSubmit={(event) => void onAsk(event)}>
        <label className="wide">
          Mã project, để hỏi Hub đã bật MCP qua HTTPS chưa
          <input
            data-testid="chatgpt-project"
            value={projectId}
            required
            maxLength={64}
            spellCheck={false}
            onChange={(event) => {
              setProjectId(event.target.value);
            }}
          />
        </label>
        <div className="actions">
          <button type="submit" data-testid="chatgpt-ask" disabled={projectId.trim() === ''}>
            Hỏi Hub
          </button>
          <button type="button" data-testid="wizard-close" onClick={onClose}>
            Đóng
          </button>
        </div>
      </form>
      <Alert problem={problem} />
      {answer !== null && (
        <p role="status" data-testid="chatgpt-hub">
          {answer.state === 'off' && 'Hub chưa bật MCP qua HTTPS. ChatGPT chưa có đường vào.'}
          {answer.state === 'on' && (
            <>
              Hub đã bật MCP qua HTTPS tại <code>{answer.resource}</code>. Điều này chưa có nghĩa là ChatGPT dùng được.
            </>
          )}
          {answer.state === 'unknown' && `Chưa biết. ${problemText(answer.problem)}`}
        </p>
      )}
    </StepFrame>
  );
}
