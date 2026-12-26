// Fills in a proposal. It starts from the waiting proposal or the approved
// profile. The text goes away with the form; nothing is kept in the browser.

import { type SyntheticEvent, useEffect, useState } from 'react';

import type { ListedDocument, Person } from '../libraryApi.ts';
import { DocPicker } from './DocPicker.tsx';
import type { KnowledgeClient, Member, Named, ProfileInput, ProfileReport } from './knowledgeApi.ts';
import { type Kind, TEMPLATES } from './templates.ts';
import { bothClocks, toLocal, toUtc } from './times.ts';
import { knowledgeError } from './wording.ts';

export interface ProfileFormProps {
  client: KnowledgeClient;
  projectId: string;
  document: ListedDocument;
  /** The other documents of the library. */
  documents: readonly ListedDocument[];
  /** As the person saw it when they opened the form. */
  report: ProfileReport;
  onDone: (report: ProfileReport) => void;
  onCancel: () => void;
  onSessionLost: () => void;
}

/** Published documents other than this one. */
const published = (documents: readonly ListedDocument[], except: string): Named[] =>
  documents.filter((row) => row.id !== except && row.state === 'active' && row.head !== null).map(({ id, path }) => ({ id, path }));

export function ProfileForm({ client, projectId, document, documents, report, onDone, onCancel, onSessionLost }: ProfileFormProps) {
  const start = report.proposed ?? report.approved;
  const [kind, setKind] = useState<string>(start?.kind ?? report.kind ?? 'business');
  const [code, setCode] = useState(start?.code ?? '');
  const [scope, setScope] = useState(start?.scope ?? '');
  const [owner, setOwner] = useState<string>(start?.owner.id ?? '');
  const [source, setSource] = useState(start?.source ?? '');
  const [tests, setTests] = useState(start?.tests ?? '');
  const [from, setFrom] = useState(toLocal(start?.effective_from ?? null));
  const [to, setTo] = useState(toLocal(start?.effective_to ?? null));
  const [supersedes, setSupersedes] = useState<Named[]>(start?.supersedes == null ? [] : [start.supersedes]);
  const [requires, setRequires] = useState<Named[]>(start?.requires ?? []);
  const [checked, setChecked] = useState<Named[]>(start?.checked.map(({ id, path }) => ({ id, path })) ?? []);
  const [members, setMembers] = useState<Member[] | null>(null);
  const [sending, setSending] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // An admin may name any member; others themselves or whoever it is now.
  useEffect(() => {
    if (!report.can_decide) return;
    let active = true;
    void client.members(projectId).then((outcome) => {
      if (active && outcome.ok) setMembers(outcome.value);
    });
    return () => {
      active = false;
    };
  }, [client, projectId, report.can_decide]);

  const fromUtc = toUtc(from);
  const toUtcValue = to === '' ? null : toUtc(to);
  const others = published(documents, document.id);
  const rules = documents
    .filter((row) => row.id !== document.id && row.state === 'active' && row.profile?.approved === true)
    .map((row) => ({ id: row.id, path: row.path }));
  const current: Person | null = start?.owner ?? null;
  const known = members ?? (current === null ? [] : [{ id: current.id, name: current.name }]);

  const submit = async (event: SyntheticEvent) => {
    event.preventDefault();
    if (sending) return;
    if (fromUtc === null || (to !== '' && toUtcValue === null)) {
      setError('invalid_effective_time');
      return;
    }
    const input: ProfileInput = {
      kind,
      code: code.trim(),
      scope,
      owner_id: owner === '' ? null : owner,
      source,
      tests,
      effective_from: fromUtc,
      effective_to: toUtcValue,
      supersedes: supersedes[0]?.id ?? null,
      requires: requires.map((one) => one.id),
      checked: checked.map((one) => one.id),
    };
    setSending(true);
    setError(null);
    const outcome = await client.propose(projectId, document.id, report.etag, input);
    setSending(false);
    if (outcome.ok) {
      onDone(outcome.value);
      return;
    }
    if (outcome.code === 'unauthenticated') onSessionLost();
    setError(outcome.code);
  };

  return (
    <form className="profile-form" data-testid="profile-form" onSubmit={(event) => void submit(event)}>
      <label>
        Loại
        <select
          value={kind}
          onChange={(event) => {
            setKind(event.target.value);
          }}
        >
          {TEMPLATES.map((template: { kind: Kind; label: string }) => (
            <option key={template.kind} value={template.kind}>
              {template.label}
            </option>
          ))}
        </select>
      </label>
      <label>
        Mã
        <input
          value={code}
          maxLength={40}
          required
          placeholder="PAY-RET-01"
          onChange={(event) => {
            setCode(event.target.value);
          }}
        />
      </label>
      <label>
        Phạm vi áp dụng
        <input
          value={scope}
          maxLength={200}
          required
          placeholder="toàn dự án"
          onChange={(event) => {
            setScope(event.target.value);
          }}
        />
      </label>
      <label>
        Người phụ trách
        <select
          value={owner}
          onChange={(event) => {
            setOwner(event.target.value);
          }}
        >
          <option value="">Tôi</option>
          {known.map((member) => (
            <option key={member.id} value={member.id}>
              {member.name}
            </option>
          ))}
        </select>
      </label>
      <label className="wide">
        Nguồn
        <input
          value={source}
          maxLength={1000}
          required
          placeholder="Mã yêu cầu, biên bản, hợp đồng"
          onChange={(event) => {
            setSource(event.target.value);
          }}
        />
      </label>
      <label className="wide">
        Test liên quan{kind === 'bug' ? '' : ' (không bắt buộc)'}
        <input
          value={tests}
          maxLength={1000}
          required={kind === 'bug'}
          placeholder="Tên test hoặc ca UAT"
          onChange={(event) => {
            setTests(event.target.value);
          }}
        />
      </label>
      <label>
        Có hiệu lực từ (giờ của máy này)
        <input
          type="datetime-local"
          step={1}
          value={from}
          required
          onChange={(event) => {
            setFrom(event.target.value);
          }}
        />
      </label>
      <label>
        Hết hiệu lực từ (để trống nếu chưa biết)
        <input
          type="datetime-local"
          step={1}
          value={to}
          onChange={(event) => {
            setTo(event.target.value);
          }}
        />
      </label>
      {fromUtc !== null && (
        <p className="muted" data-testid="profile-times">
          Từ {bothClocks(fromUtc)}
          {toUtcValue === null ? '' : ` đến trước ${bothClocks(toUtcValue)}`}
        </p>
      )}
      <DocPicker
        label="Thay cho"
        hint="Tài liệu cũ có hồ sơ đã duyệt, cùng mã và phạm vi. Từ lúc tài liệu này có hiệu lực, tìm kiếm không trả bản cũ nữa, kể cả khi tài liệu này bị thu hồi."
        options={rules}
        picked={supersedes}
        max={1}
        testId="pick-supersedes"
        onChange={setSupersedes}
      />
      <DocPicker
        label="Ngoại lệ bắt buộc"
        hint="Luôn được trả cùng tài liệu này. Nếu người đọc không xem được ngoại lệ, tài liệu này cũng bị ẩn."
        options={others}
        picked={requires}
        max={20}
        testId="pick-requires"
        onChange={setRequires}
      />
      <DocPicker
        label="Nguồn đã đối chiếu"
        hint="Hub ghi đúng revision đang công bố lúc bạn gửi. Nếu nguồn đổi trước khi duyệt thì phải đối chiếu lại."
        options={others}
        picked={checked}
        max={20}
        testId="pick-checked"
        onChange={setChecked}
      />
      {error !== null && (
        <p role="alert" className="offline" data-testid="profile-error">
          {knowledgeError(error)}
        </p>
      )}
      <div className="actions">
        <button type="submit" data-testid="profile-submit" disabled={sending}>
          {sending ? 'Đang gửi…' : 'Gửi đề xuất'}
        </button>
        <button type="button" onClick={onCancel} disabled={sending}>
          Đóng biểu mẫu
        </button>
      </div>
    </form>
  );
}
