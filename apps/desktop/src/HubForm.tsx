// Adding a Hub: the address and, when Windows does not know the Hub's CA,
// the CA file from the administrator. The person sees what the Hub reports
// and the certificate's fingerprint before trusting it. There is no way to
// go on with a certificate this machine cannot check.

import { HubDetails } from '@rag-studio/ui';
import { type SyntheticEvent, useState } from 'react';

import type { DesktopClient, HubReport, Problem } from './client.ts';
import { problemText } from './words.ts';

interface Seen {
  report: HubReport;
  caFile: string | null;
}

export function HubForm({ client, onTrusted }: { client: DesktopClient; onTrusted: (url: string) => void }) {
  const [address, setAddress] = useState('');
  const [caFile, setCaFile] = useState('');
  const [seen, setSeen] = useState<Seen | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [busy, setBusy] = useState(false);

  const edited = () => {
    setSeen(null);
    setProblem(null);
  };

  const onCheck = async (event: SyntheticEvent<HTMLFormElement>) => {
    event.preventDefault();
    const ca = caFile.trim() === '' ? null : caFile.trim();
    setBusy(true);
    edited();
    const result = await client.checkHub(address, ca);
    setBusy(false);
    if (result.ok) setSeen({ report: result.value, caFile: ca });
    else setProblem(result.problem);
  };

  const onPick = async () => {
    const result = await client.pickCaFile();
    if (!result.ok) setProblem(result.problem);
    else if (result.value !== null) {
      edited();
      setCaFile(result.value);
    }
  };

  const onTrust = async () => {
    if (seen === null) return;
    setBusy(true);
    const result = await client.trustHub(seen.report.url, seen.caFile);
    setBusy(false);
    if (!result.ok) {
      setSeen(null);
      setProblem(result.problem);
      return;
    }
    setAddress('');
    setCaFile('');
    setSeen(null);
    onTrusted(result.value.url);
  };

  return (
    <div data-testid="hub-form">
      <form onSubmit={(event) => void onCheck(event)}>
        <label className="wide">
          Địa chỉ Hub
          <input
            data-testid="hub-address"
            value={address}
            required
            maxLength={300}
            placeholder="https://rag.congty.noi-bo"
            spellCheck={false}
            onChange={(event) => {
              edited();
              setAddress(event.target.value);
            }}
          />
        </label>
        <label className="wide">
          File CA của Hub (chỉ khi quản trị viên cung cấp)
          <input
            data-testid="hub-ca"
            value={caFile}
            maxLength={1000}
            placeholder="Để trống nếu Windows đã tin chứng chỉ"
            spellCheck={false}
            onChange={(event) => {
              edited();
              setCaFile(event.target.value);
            }}
          />
        </label>
        <div className="actions">
          <button type="button" onClick={() => void onPick()} disabled={busy}>
            Chọn file CA…
          </button>
          <button type="submit" data-testid="hub-check" disabled={busy || address.trim() === ''}>
            Kiểm tra Hub
          </button>
        </div>
      </form>
      {busy && <p role="status">Đang hỏi Hub…</p>}
      {problem !== null && (
        <p role="alert" className="offline" data-testid="hub-form-problem">
          {problemText(problem)}
        </p>
      )}
      {seen !== null && (
        <div className="found" data-testid="hub-found">
          <p>
            <code>{seen.report.url}</code>
          </p>
          <HubDetails state={seen.report.health} />
          {seen.report.health.kind === 'offline' && (
            <p data-testid="hub-form-problem">{problemText(seen.report.health.problem)}</p>
          )}
          {seen.report.fingerprints.map((print) => (
            <p key={print}>
              Dấu vân tay SHA-256 của CA. So với dấu quản trị viên gửi cho bạn:
              <code className="print" data-testid="hub-fingerprint">
                {print}
              </code>
            </p>
          ))}
          {seen.report.health.kind === 'online' && (
            <button type="button" data-testid="hub-trust" onClick={() => void onTrust()} disabled={busy}>
              Tin cậy Hub này
            </button>
          )}
        </div>
      )}
    </div>
  );
}
