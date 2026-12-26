// Pairing this machine with one project by a code from the Hub's Web page:
// the same steps for an AI that reads and for a folder that sends drafts.

import { CHANNEL_LABELS } from '@rag-studio/ui';
import { type ReactNode, type SyntheticEvent, useEffect, useRef, useState } from 'react';

import type { DesktopClient, PairState, Problem, Result } from './client.ts';
import { problemText, readPairCommand } from './words.ts';

/** How often the window asks whether the person confirmed the device. */
export const PAIR_POLL_MS = 1000;

export function Actions({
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

export function Alert({ problem }: { problem: Problem | null }) {
  if (problem === null) return null;
  return (
    <p role="alert" className="offline" data-testid="wizard-problem">
      {problemText(problem)}
    </p>
  );
}

export function PairNew({
  client,
  hub,
  computer,
  start,
  how,
  onReady,
  onClose,
}: {
  client: DesktopClient;
  hub: string;
  computer: string;
  /** Sends the code: for an AI that reads, or for a folder that sends. */
  start: (projectId: string, device: string, code: string) => Promise<Result<null>>;
  /** What to choose on the Web page before asking for a code. */
  how: ReactNode;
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
    const result = await start(projectId, device, code);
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
          Mở Web, vào <strong>Kết nối AI</strong>, {how}, rồi bấm <strong>Tạo mã ghép</strong>.{' '}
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
