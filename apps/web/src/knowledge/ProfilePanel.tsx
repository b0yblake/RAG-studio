// The profile of one document: what is approved, how it stands now, what
// waits for a decision, and what was decided before (L12-T01).

import { type ReactNode, useEffect, useState } from 'react';

import type { Outcome } from '../api.ts';
import { when } from '../labels.ts';
import type { ListedDocument } from '../libraryApi.ts';
import type { Decision, KnowledgeClient, Named, Profile, ProfileReport } from './knowledgeApi.ts';
import { ProfileForm } from './ProfileForm.tsx';
import { KIND_LABELS } from './templates.ts';
import { bothClocks } from './times.ts';
import { PROFILE_STATES, knowledgeError, standingText } from './wording.ts';

export interface ProfilePanelProps {
  client: KnowledgeClient;
  projectId: string;
  document: ListedDocument;
  documents: readonly ListedDocument[];
  /** Changes whenever the library changed: the report is taken again. */
  version: string | null;
  onOpen: (documentId: string) => void;
  onChanged: () => void;
  onSessionLost: () => void;
}

function Links({ items, onOpen }: { items: readonly Named[]; onOpen: (id: string) => void }) {
  return items.map((item, index) => (
    <span key={item.id}>
      {index > 0 && ', '}
      <button
        type="button"
        className="link"
        onClick={() => {
          onOpen(item.id);
        }}
      >
        {item.path}
      </button>
    </span>
  ));
}

function Fact({ name, children }: { name: string; children: ReactNode }) {
  return (
    <>
      <dt>{name}</dt>
      <dd>{children}</dd>
    </>
  );
}

function Facts({ profile, onOpen, testId }: { profile: Profile; onOpen: (id: string) => void; testId: string }) {
  return (
    <dl className="facts" data-testid={testId}>
      <Fact name="Loại">{KIND_LABELS[profile.kind] ?? profile.kind}</Fact>
      <Fact name="Mã">
        <code>{profile.code}</code>
      </Fact>
      <Fact name="Phạm vi">{profile.scope}</Fact>
      <Fact name="Người phụ trách">
        {profile.owner.name}
        {!profile.owner.active && <span className="badge">Không còn trong project</span>}
      </Fact>
      <Fact name="Nguồn">{profile.source}</Fact>
      {profile.tests !== '' && <Fact name="Test liên quan">{profile.tests}</Fact>}
      <Fact name="Có hiệu lực từ">{bothClocks(profile.effective_from)}</Fact>
      <Fact name="Hết hiệu lực từ">{profile.effective_to === null ? 'chưa định' : bothClocks(profile.effective_to)}</Fact>
      {profile.supersedes !== null && (
        <Fact name="Thay cho">
          <Links items={[profile.supersedes]} onOpen={onOpen} />
        </Fact>
      )}
      {profile.requires.length > 0 && (
        <Fact name="Ngoại lệ bắt buộc">
          <Links items={profile.requires} onOpen={onOpen} />
        </Fact>
      )}
      {profile.checked.length > 0 && (
        <Fact name="Đã đối chiếu">
          {profile.checked.map((source) => (
            <div key={source.id}>
              <Links items={[source]} onOpen={onOpen} /> · revision <code>{source.revision_id.slice(0, 8)}</code>
              {!source.current && <span className="badge">Nguồn đã có bản khác</span>}
            </div>
          ))}
        </Fact>
      )}
    </dl>
  );
}

/** The document an approval would stop replacing, or replace only later: it
 * may be in effect again, which nobody should learn from a search (K03). */
function setFree(approved: Profile | null, proposed: Profile): { document: Named; until: string | null } | null {
  const old = approved?.supersedes ?? null;
  if (approved === null || old === null) return null;
  if (proposed.supersedes?.id !== old.id) return { document: old, until: null };
  return proposed.effective_from > approved.effective_from ? { document: old, until: proposed.effective_from } : null;
}

export function ProfilePanel({
  client,
  projectId,
  document,
  documents,
  version,
  onOpen,
  onChanged,
  onSessionLost,
}: ProfilePanelProps) {
  const [loaded, setLoaded] = useState<Outcome<ProfileReport> | null>(null);
  const [form, setForm] = useState<ProfileReport | null>(null);
  const [reason, setReason] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    void client.profile(projectId, document.id).then((outcome) => {
      if (!active) return;
      if (!outcome.ok && outcome.code === 'unauthenticated') onSessionLost();
      setLoaded(outcome);
    });
    return () => {
      active = false;
    };
  }, [client, projectId, document.id, version, onSessionLost]);

  if (loaded === null) return <p role="status">Đang tải hồ sơ…</p>;
  if (!loaded.ok) {
    return (
      <p role="alert" className="offline">
        {knowledgeError(loaded.code)}
      </p>
    );
  }
  const report = loaded.value;
  const { approved, proposed } = report;
  const freed = proposed === null ? null : setFree(approved, proposed);

  /** Decides on the proposal that is on the screen, no other. */
  const decide = async (decision: Decision) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    const outcome = await client.decide(projectId, document.id, report.etag, decision);
    setBusy(false);
    if (outcome.ok) {
      setLoaded(outcome);
      setReason('');
      onChanged();
      return;
    }
    if (outcome.code === 'unauthenticated') onSessionLost();
    setError(outcome.code);
    if (outcome.code === 'etag_mismatch') onChanged();
  };

  return (
    <div data-testid="profile-panel">
      {approved === null ? (
        <p data-testid="profile-none">
          {report.kind === null
            ? 'Tài liệu này không có hồ sơ. Nó được tìm thấy ngay khi công bố, không có ngày hiệu lực.'
            : 'Tài liệu này chưa có hồ sơ được duyệt nên chưa công bố được.'}
        </p>
      ) : (
        <>
          {report.standing !== null && (
            <p data-testid="profile-standing">
              <strong>{standingText(report.standing, approved.effective_from, approved.effective_to)}</strong>
              {report.standing === 'withheld' && ' vì một tài liệu đi kèm hoặc bản thay không dùng được hoặc không hiển thị với bạn.'}
            </p>
          )}
          {report.replaced_by !== null && (
            <p data-testid="profile-replaced-by">
              Bị thay bởi <Links items={[report.replaced_by]} onOpen={onOpen} /> từ {bothClocks(report.replaced_by.from)}
              {!report.replaced_by.published && ' (bản thay chưa công bố nên chưa có tác dụng)'}.
            </p>
          )}
          <Facts profile={approved} onOpen={onOpen} testId="profile-approved" />
          <p className="muted">
            Đề xuất: {approved.proposed_by}, {when(approved.proposed_at)} · Duyệt: {approved.decided_by ?? '—'},{' '}
            {when(approved.decided_at)}
          </p>
        </>
      )}
      {report.required_by.length > 0 && (
        <p data-testid="profile-required-by">
          Là ngoại lệ bắt buộc của <Links items={report.required_by} onOpen={onOpen} />.
        </p>
      )}

      {proposed !== null && (
        <section className="proposal" aria-label="Đề xuất chờ duyệt" data-testid="profile-proposed">
          <h4>Đề xuất chờ duyệt</h4>
          <p className="muted">
            {proposed.proposed_by} gửi {when(proposed.proposed_at)}. Trong lúc chờ, tài liệu này không công bố bản mới được.
          </p>
          <Facts profile={proposed} onOpen={onOpen} testId="profile-proposed-facts" />
          {freed !== null && (
            <p className="offline" data-testid="proposal-frees">
              Nếu duyệt, <Links items={[freed.document]} onOpen={onOpen} />{' '}
              {freed.until === null ? 'không còn bị tài liệu này thay' : `chỉ bị thay từ ${bothClocks(freed.until)}`} và có thể có hiệu lực
              lại.
            </p>
          )}
          <div className="actions">
            {report.can_decide && (
              <>
                <button type="button" data-testid="profile-approve" disabled={busy} onClick={() => void decide({ decision: 'approve' })}>
                  Duyệt
                </button>
                <label>
                  Lý do từ chối
                  <input
                    value={reason}
                    maxLength={500}
                    onChange={(event) => {
                      setReason(event.target.value);
                    }}
                  />
                </label>
                <button
                  type="button"
                  data-testid="profile-reject"
                  disabled={busy || reason.trim() === ''}
                  onClick={() => void decide({ decision: 'reject', reason })}
                >
                  Từ chối
                </button>
              </>
            )}
            {report.can_propose && (
              <button type="button" data-testid="profile-cancel" disabled={busy} onClick={() => void decide({ decision: 'cancel' })}>
                Rút đề xuất
              </button>
            )}
          </div>
        </section>
      )}
      {error !== null && (
        <p role="alert" className="offline" data-testid="decision-error">
          {knowledgeError(error)}
        </p>
      )}

      {report.can_propose && form === null && (
        <button
          type="button"
          data-testid="profile-edit"
          onClick={() => {
            setForm(report);
          }}
        >
          {approved === null && proposed === null ? 'Đề xuất hồ sơ' : 'Đề xuất thay đổi'}
        </button>
      )}
      {form !== null && (
        <>
          {form.etag !== report.etag && (
            <p role="status" className="offline" data-testid="form-stale">
              Hồ sơ đã đổi sau khi bạn mở biểu mẫu. Đóng biểu mẫu để xem bản mới; phần đang điền sẽ mất.
            </p>
          )}
          <ProfileForm
            client={client}
            projectId={projectId}
            document={document}
            documents={documents}
            report={form}
            onDone={(next) => {
              setForm(null);
              setLoaded({ ok: true, value: next });
              onChanged();
            }}
            onCancel={() => {
              setForm(null);
            }}
            onSessionLost={onSessionLost}
          />
        </>
      )}

      {report.history.length > 0 && (
        <details data-testid="profile-history">
          <summary>Hồ sơ trước đây ({String(report.history.length)})</summary>
          <ul>
            {report.history.map((past) => (
              <li key={past.id}>
                {PROFILE_STATES[past.state] ?? past.state} · <code>{past.code}</code> · từ {bothClocks(past.effective_from)} · {past.proposed_by}{' '}
                gửi {when(past.proposed_at)}
                {past.decided_by !== null && ` · ${past.decided_by} quyết định ${when(past.decided_at)}`}
                {past.reason !== null && past.reason !== '' && ` · ${past.reason}`}
              </li>
            ))}
          </ul>
        </details>
      )}
    </div>
  );
}
