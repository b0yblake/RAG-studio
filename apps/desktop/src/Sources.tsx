// Nguồn đồng bộ (L11, ADR 0013): folders of this machine whose files go to
// a project as drafts. Three things are always told apart: the file here,
// the person's draft on the Hub, and the version everybody reads. The
// window never publishes or withdraws: that is done on the Web.

import { when } from '@rag-studio/ui';
import { type SyntheticEvent, useCallback, useEffect, useState } from 'react';

import type {
  DesktopClient,
  Overview,
  Problem,
  Relations,
  Result,
  Source,
  SourceFile,
  SourceKind,
  SourcePreview,
  Uplink,
} from './client.ts';
import { Alert, PairNew } from './Pair.tsx';
import { FILE_STATES, LEFT_OUT, phaseText, problemText, projectText, SIDES, whyText } from './words.ts';

/** How often the open tab asks this machine again; no request to the Hub. */
export const SOURCES_POLL_MS = 2000;

interface SourcesProps {
  client: DesktopClient;
  overview: Overview;
  onAddHub: () => void;
}

export function Sources({ client, overview, onAddHub }: SourcesProps) {
  const [uplinks, setUplinks] = useState<Uplink[] | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [adding, setAdding] = useState(false);
  const [note, setNote] = useState<string | null>(null);

  const reload = useCallback(async () => {
    const result = await client.sources();
    if (result.ok) setUplinks(result.value);
    setProblem(result.ok ? null : result.problem);
  }, [client]);

  useEffect(() => {
    let live = true;
    const look = () => {
      void client.sources().then((result) => {
        if (!live) return;
        if (result.ok) setUplinks(result.value);
        setProblem(result.ok ? null : result.problem);
      });
    };
    look();
    const timer = setInterval(look, SOURCES_POLL_MS);
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, [client]);

  if (adding) {
    return (
      <AddSource
        client={client}
        overview={overview}
        uplinks={(uplinks ?? []).filter((item) => !item.stopped)}
        reload={reload}
        onAddHub={onAddHub}
        onClose={(done) => {
          setAdding(false);
          setNote(done);
          void reload();
        }}
      />
    );
  }
  return (
    <>
      <p className="hint first">
        Gửi file bạn chọn trong một thư mục lên Hub dưới dạng <strong>nháp</strong>. Người khác chỉ đọc
        được nội dung sau khi bạn công bố trên trang Web. Kết nối AI không làm thư mục thành nguồn đồng bộ.
      </p>
      <div className="actions first">
        <button
          type="button"
          data-testid="add-source"
          onClick={() => {
            setNote(null);
            setAdding(true);
          }}
        >
          Thêm thư mục
        </button>
      </div>
      {note !== null && (
        <p role="status" className="ready" data-testid="sources-note">
          {note}
        </p>
      )}
      <Alert problem={problem} />
      {uplinks?.length === 0 && <p data-testid="no-sources">Máy này chưa gửi thư mục nào lên Hub.</p>}
      {uplinks?.map((uplink) => (
        <UplinkCard key={uplink.binding_id} client={client} uplink={uplink} reload={reload} onNote={setNote} />
      ))}
    </>
  );
}

type Run = (work: () => Promise<Result<unknown>>) => Promise<boolean>;

/** One piece of work at a time for a card, with its problem. */
function useWork(reload: () => Promise<void>): { busy: boolean; problem: Problem | null; run: Run } {
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const run = async (work: () => Promise<Result<unknown>>) => {
    setBusy(true);
    const result = await work();
    setProblem(result.ok ? null : result.problem);
    await reload();
    setBusy(false);
    return result.ok;
  };
  return { busy, problem, run };
}

function UplinkCard({
  client,
  uplink,
  reload,
  onNote,
}: {
  client: DesktopClient;
  uplink: Uplink;
  reload: () => Promise<void>;
  onNote: (note: string) => void;
}) {
  const [asking, setAsking] = useState(false);
  const { busy, problem, run } = useWork(reload);
  const heading = `uplink-${uplink.binding_id}`;

  const onDisconnect = () =>
    run(async () => {
      const result = await client.disconnectSource(uplink.binding_id);
      if (result.ok) {
        setAsking(false);
        onNote(
          result.value
            ? 'Đã gỡ kết nối và thu hồi quyền gửi tại Hub.'
            : 'Đã gỡ kết nối. Máy này không gửi gì nữa. Quyền tại Hub sẽ được thu hồi khi có lại kết nối.',
        );
      }
      return result;
    });

  return (
    <section className="card" aria-labelledby={heading} data-testid="uplink" data-project={uplink.project_id}>
      <h2 id={heading}>{projectText(uplink)}</h2>
      <dl>
        <dt>Hub</dt>
        <dd>
          <code>{uplink.hub}</code>
        </dd>
        <dt>Thiết bị</dt>
        <dd>{uplink.device_label}</dd>
        <dt>Quyền</dt>
        <dd>Chỉ gửi nháp, không đọc kho, hết hạn {when(uplink.expires_at)}</dd>
      </dl>
      {uplink.stopped && (
        <div data-testid="uplink-stopped">
          <p role="status">
            Đã gỡ kết nối trên máy này, không gửi gì nữa. Hub chưa nhận được yêu cầu thu hồi quyền; ứng dụng sẽ tự gửi lại
            khi có kết nối.
          </p>
          <button
            type="button"
            data-testid="abandon"
            disabled={busy}
            onClick={() => void run(() => client.abandonSource(uplink.binding_id))}
          >
            Xóa khỏi máy, tôi sẽ thu hồi trên Web
          </button>
        </div>
      )}
      {!uplink.stopped && uplink.sources.length === 0 && (
        <p className="muted">Chưa có thư mục nào dùng kết nối này. Bấm “Thêm thư mục” để chọn.</p>
      )}
      {!uplink.stopped &&
        uplink.sources.map((source) => <SourceBlock key={source.id} client={client} source={source} reload={reload} />)}
      <Alert problem={problem} />
      {!uplink.stopped &&
        (asking ? (
          <div role="group" aria-label="Xác nhận gỡ kết nối">
            <p>
              Máy này sẽ ngừng gửi ngay, kể cả sau khi có lại mạng. Nháp và bản công bố trên Hub giữ nguyên. File trên máy
              không bị đụng tới.
            </p>
            <div className="actions">
              <button type="button" data-testid="disconnect-confirm" disabled={busy} onClick={() => void onDisconnect()}>
                Gỡ kết nối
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
            data-testid="disconnect"
            disabled={busy}
            onClick={() => {
              setAsking(true);
            }}
          >
            Gỡ kết nối…
          </button>
        ))}
    </section>
  );
}

function SourceBlock({
  client,
  source,
  reload,
}: {
  client: DesktopClient;
  source: Source;
  reload: () => Promise<void>;
}) {
  const [review, setReview] = useState<SourcePreview | null>(null);
  const { busy, problem, run } = useWork(reload);
  const { text, bad } = phaseText(source);
  const paused = source.phase === 'paused';
  const otherBranch = source.phase === 'held' && source.reason === 'other_branch';

  const onReview = () =>
    run(async () => {
      const result = await client.reviewSource(source.id);
      if (result.ok) setReview(result.value);
      return result;
    });

  return (
    <div className="source" data-testid="source" data-source={source.id}>
      <h3>
        <code>{source.root}</code> · {source.kind === 'docs' ? 'tài liệu trong docs/rag' : 'mã nguồn TypeScript, JavaScript'}
      </h3>
      <p className="muted">
        {source.branch === null ? 'Không nằm trong kho Git.' : `Chỉ gửi từ nhánh ${source.branch}.`}{' '}
        {source.prefix !== '' && (
          <>
            Đặt trên Hub dưới <code>{source.prefix}/</code>.{' '}
          </>
        )}
        {source.checked_at !== null && `Kiểm tra lần cuối ${when(new Date(source.checked_at * 1000).toISOString())}.`}
      </p>
      <p role={bad ? 'alert' : 'status'} className={bad ? 'offline' : undefined} data-testid="source-phase">
        {text}
      </p>
      <table data-testid="source-files">
        <thead>
          <tr>
            <th scope="col">File</th>
            <th scope="col">Trên máy</th>
            <th scope="col">Nháp của bạn trên Hub</th>
            <th scope="col">Bản công bố</th>
            <th scope="col">Trạng thái</th>
          </tr>
        </thead>
        <tbody>
          {source.files.map((file) => (
            <FileRow
              key={file.rel}
              file={file}
              busy={busy}
              onDecide={(choice) => void run(() => client.decideSourceFile(source.id, file.rel, choice))}
            />
          ))}
        </tbody>
      </table>
      {source.new_files.length > 0 && (
        <div data-testid="new-files">
          <p>
            <strong>{source.new_files.length} file mới, chưa gửi.</strong> Hub chưa biết tên các file này.
          </p>
          <ul>
            {source.new_files.slice(0, 20).map((file) => (
              <li key={file.rel}>
                <code>{file.rel}</code>
                {file.renamed_from !== undefined && (
                  <span className="muted">
                    {' '}
                    có vẻ đổi tên từ <code>{file.renamed_from}</code>
                  </span>
                )}
              </li>
            ))}
            {source.new_files.length > 20 && <li>và {source.new_files.length - 20} file khác</li>}
          </ul>
        </div>
      )}
      <Alert problem={problem} />
      {review === null ? (
        <div className="actions">
          <button type="button" data-testid="source-review" disabled={busy} onClick={() => void onReview()}>
            {otherBranch ? 'Xem và chọn lại theo nhánh đang mở…' : 'Chọn lại file…'}
          </button>
          <button
            type="button"
            data-testid="source-check"
            disabled={busy || paused}
            onClick={() => void run(() => client.checkSource(source.id))}
          >
            Kiểm tra ngay
          </button>
          <button
            type="button"
            data-testid="source-pause"
            disabled={busy}
            onClick={() => void run(() => client.pauseSource(source.id, !paused))}
          >
            {paused ? 'Chạy tiếp' : 'Tạm dừng'}
          </button>
          <button
            type="button"
            data-testid="source-remove"
            disabled={busy}
            onClick={() => void run(() => client.removeSource(source.id))}
          >
            Ngừng gửi thư mục này
          </button>
        </div>
      ) : (
        <Choose
          client={client}
          preview={review}
          chosen={source.files.map((file) => file.rel)}
          busy={busy}
          label={(count) => `Từ nay gửi ${String(count)} file này`}
          onClose={() => {
            setReview(null);
          }}
          onChoose={async (files, instructionsRead) => {
            const done = await run(() =>
              client.agreeSource(source.id, { branch: review.branch, files, instructions_read: instructionsRead }),
            );
            if (done) setReview(null);
          }}
        />
      )}
    </div>
  );
}

function FileRow({
  file,
  busy,
  onDecide,
}: {
  file: SourceFile;
  busy: boolean;
  onDecide: (choice: 'send_mine' | 'keep_hub') => void;
}) {
  const here =
    file.state === 'missing'
      ? 'Không còn file'
      : file.state === 'left_out'
        ? 'Không gửi'
        : file.changed_here
          ? 'Có thay đổi chưa gửi'
          : 'Đã khớp lần gửi cuối';
  const canDecide = file.state === 'conflict' || file.state === 'kept_hub';
  return (
    <tr data-testid="source-file" data-state={file.state}>
      <th scope="row">
        <code>{file.rel}</code>
      </th>
      <td>{here}</td>
      <td>{SIDES[file.draft]}</td>
      <td>{SIDES[file.published]}</td>
      <td>
        <strong>{FILE_STATES[file.state]}</strong>
        {file.why !== null && <div>{whyText(file.why)}</div>}
        {file.state === 'missing' && (
          <div>Tài liệu trên Hub vẫn còn. Nếu không dùng nữa, hãy nhờ quản trị project thu hồi.</div>
        )}
        {file.state === 'left_out' && <div>Bản trên Hub giữ nguyên, thay đổi mới không được gửi.</div>}
        {canDecide && (
          <div className="actions">
            <button
              type="button"
              disabled={busy}
              aria-label={`Gửi bản trên máy của ${file.rel} thành nháp mới`}
              onClick={() => {
                onDecide('send_mine');
              }}
            >
              Gửi bản trên máy thành nháp mới
            </button>
            {file.state === 'conflict' && (
              <button
                type="button"
                disabled={busy}
                aria-label={`Giữ bản trên Hub của ${file.rel}`}
                onClick={() => {
                  onDecide('keep_hub');
                }}
              >
                Giữ bản trên Hub
              </button>
            )}
          </div>
        )}
      </td>
    </tr>
  );
}

const size = (bytes: number) => (bytes < 1024 ? `${String(bytes)} B` : `${String(Math.ceil(bytes / 1024))} KB`);

/** What a folder would send, for the person to choose from. */
function Choose({
  client,
  preview,
  chosen,
  busy,
  label,
  onChoose,
  onClose,
}: {
  client: DesktopClient;
  preview: SourcePreview;
  chosen: readonly string[];
  busy: boolean;
  label: (count: number) => string;
  onChoose: (files: string[], instructionsRead: boolean) => Promise<void> | void;
  onClose: () => void;
}) {
  const [picked, setPicked] = useState<ReadonlySet<string>>(() => new Set(chosen));
  const [read, setRead] = useState(false);
  const files = preview.files.filter((file) => picked.has(file.rel)).map((file) => file.rel);
  const counts = Object.entries(preview.left_out_counts);
  const total = counts.reduce((sum, [, count]) => sum + count, 0);

  const toggle = (rel: string, on: boolean) => {
    setPicked((now) => {
      const next = new Set(now);
      if (on) next.add(rel);
      else next.delete(rel);
      return next;
    });
  };

  return (
    <div className="found" data-testid="choose">
      <p>
        <strong data-testid="nothing-sent">Chưa có gì được gửi.</strong> Danh sách này chỉ được đọc trên máy của bạn.
      </p>
      <dl>
        <dt>Thư mục</dt>
        <dd>
          <code>{preview.root}</code>
        </dd>
        <dt>Nhánh Git</dt>
        <dd data-testid="choose-branch">
          {preview.branch === null
            ? 'Không nằm trong kho Git'
            : `${preview.branch}${preview.commit === null ? '' : ` · ${preview.commit.slice(0, 8)}`}`}
        </dd>
      </dl>
      {preview.instructions.map((item) => (
        <details key={item.rel} open data-testid="instructions">
          <summary>
            Hướng dẫn cho AI trong kho: <code>{item.rel}</code>
          </summary>
          <pre className="excerpt">{item.text}</pre>
        </details>
      ))}
      {preview.instructions.length > 0 && (
        <label className="check">
          <input
            type="checkbox"
            data-testid="instructions-read"
            checked={read}
            onChange={(event) => {
              setRead(event.target.checked);
            }}
          />
          Tôi đã đọc hướng dẫn trên và được phép gửi các file dưới đây. File hướng dẫn không được gửi.
        </label>
      )}
      {preview.files.length === 0 ? (
        <p data-testid="nothing-to-send">Không có file nào gửi được trong thư mục này.</p>
      ) : (
        <fieldset>
          <legend>
            File gửi được ({files.length}/{preview.files.length} đã chọn)
          </legend>
          <div className="actions">
            <button
              type="button"
              onClick={() => {
                setPicked(new Set(preview.files.map((file) => file.rel)));
              }}
            >
              Chọn tất cả
            </button>
            <button
              type="button"
              onClick={() => {
                setPicked(new Set());
              }}
            >
              Bỏ chọn
            </button>
          </div>
          <div className="choices">
            {preview.files.map((file) => (
              <label className="check" key={file.rel}>
                <input
                  type="checkbox"
                  data-testid="choice"
                  checked={picked.has(file.rel)}
                  onChange={(event) => {
                    toggle(file.rel, event.target.checked);
                  }}
                />
                <span>
                  <code>{file.rel}</code>{' '}
                  <span className="muted">
                    {size(file.size)}, trên Hub: <code>{file.path}</code>
                  </span>
                </span>
              </label>
            ))}
          </div>
        </fieldset>
      )}
      {preview.kind === 'code' && preview.files.length > 0 && (
        <RelatedFiles client={client} preview={preview} chosen={files} onAdd={toggle} />
      )}
      {total > 0 && (
        <details data-testid="left-out">
          <summary>{total} mục bị loại, không bao giờ được gửi</summary>
          <ul>
            {counts.map(([reason, count]) => (
              <li key={reason}>
                {LEFT_OUT[reason] ?? reason}: {count}
                <ul>
                  {preview.left_out
                    .filter((item) => item.reason === reason)
                    .slice(0, 20)
                    .map((item) => (
                      <li key={item.rel}>
                        <code>
                          {item.rel}
                          {item.folder && '/'}
                        </code>
                      </li>
                    ))}
                </ul>
              </li>
            ))}
          </ul>
        </details>
      )}
      <div className="actions">
        <button
          type="button"
          data-testid="choose-confirm"
          disabled={busy || files.length === 0 || (preview.instructions.length > 0 && !read)}
          onClick={() => void onChoose(files, read)}
        >
          {label(files.length)}
        </button>
        <button type="button" data-testid="choose-close" disabled={busy} onClick={onClose}>
          Đóng
        </button>
      </div>
    </div>
  );
}

/** What the chosen code uses, from an index the repository already has. */
function RelatedFiles({
  client,
  preview,
  chosen,
  onAdd,
}: {
  client: DesktopClient;
  preview: SourcePreview;
  chosen: string[];
  onAdd: (rel: string, on: boolean) => void;
}) {
  const [found, setFound] = useState<Relations | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [busy, setBusy] = useState(false);

  if (preview.graph !== 'ready') {
    return (
      <p className="muted" data-testid="graph-state">
        {problemText({ code: preview.graph === 'no_tool' ? 'no_codegraph' : 'no_codegraph_index', message: '' })}
      </p>
    );
  }
  const onAsk = async () => {
    setBusy(true);
    const result = await client.relatedFiles(preview.root, preview.folder, chosen);
    setBusy(false);
    setFound(result.ok ? result.value : null);
    setProblem(result.ok ? null : result.problem);
  };
  const offered = new Set(preview.files.map((file) => file.rel));
  const left = found?.related.filter((item) => offered.has(item.rel) && !chosen.includes(item.rel)) ?? [];
  return (
    <div data-testid="related">
      <button
        type="button"
        data-testid="related-ask"
        disabled={busy || chosen.length === 0}
        onClick={() => void onAsk()}
      >
        Tìm file mà mã đã chọn dùng tới
      </button>
      {busy && <p role="status">Đang đọc chỉ mục CodeGraph trên máy này…</p>}
      <Alert problem={problem} />
      {found !== null && (
        <>
          <p role="status">
            {left.length === 0
              ? 'Không thấy file nào khác được dùng tới.'
              : `${String(left.length)} file được dùng tới nhưng chưa chọn.`}
            {found.asked < found.symbols && ` Mới hỏi ${String(found.asked)}/${String(found.symbols)} symbol.`}
            {found.outdated && ' Chỉ mục cũ hơn file trên đĩa nên có thể thiếu.'}
          </p>
          <ul>
            {left.map((item) => (
              <li key={item.rel}>
                <code>{item.rel}</code> <span className="muted">dùng trong {item.used_by.join(', ')}</span>{' '}
                <button
                  type="button"
                  aria-label={`Chọn thêm ${item.rel}`}
                  onClick={() => {
                    onAdd(item.rel, true);
                  }}
                >
                  Chọn thêm
                </button>
              </li>
            ))}
          </ul>
        </>
      )}
    </div>
  );
}

// -------------------------------------------------------------- adding ----

interface Picked {
  kind: SourceKind;
  dir: string;
  prefix: string | null;
  preview: SourcePreview;
  files: string[];
  read: boolean;
}

/** First the folder and its files, on this machine; only then a project. */
function AddSource({
  client,
  overview,
  uplinks,
  reload,
  onAddHub,
  onClose,
}: {
  client: DesktopClient;
  overview: Overview;
  uplinks: Uplink[];
  reload: () => Promise<void>;
  onAddHub: () => void;
  onClose: (note: string | null) => void;
}) {
  const [kind, setKind] = useState<SourceKind>('docs');
  const [dir, setDir] = useState('');
  const [prefix, setPrefix] = useState('');
  const [preview, setPreview] = useState<SourcePreview | null>(null);
  const [picked, setPicked] = useState<Picked | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [busy, setBusy] = useState(false);

  const edited = () => {
    setPreview(null);
    setProblem(null);
  };
  const place = prefix.trim() === '' ? null : prefix.trim();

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
    setBusy(true);
    const result = await client.previewSource(kind, dir, place);
    setBusy(false);
    if (result.ok) setPreview(result.value);
    else setProblem(result.problem);
  };

  if (picked !== null) {
    return (
      <SendTo
        client={client}
        overview={overview}
        uplinks={uplinks}
        reload={reload}
        picked={picked}
        onAddHub={onAddHub}
        onBack={() => {
          setPicked(null);
        }}
        onDone={onClose}
      />
    );
  }
  return (
    <section className="card" aria-labelledby="add-source-heading" data-testid="add-source-form">
      <h2 id="add-source-heading">Bước 1/2 · Chọn file</h2>
      <form onSubmit={(event) => void onPreview(event)}>
        <fieldset>
          <legend>Gửi loại nào</legend>
          <label className="check">
            <input
              type="radio"
              name="kind"
              value="docs"
              checked={kind === 'docs'}
              onChange={() => {
                edited();
                setKind('docs');
              }}
            />
            Tài liệu Markdown trong <code>docs/rag</code>
          </label>
          <label className="check">
            <input
              type="radio"
              name="kind"
              value="code"
              checked={kind === 'code'}
              onChange={() => {
                edited();
                setKind('code');
              }}
            />
            Mã nguồn TypeScript, JavaScript
          </label>
        </fieldset>
        <label className="wide">
          Thư mục dự án
          <input
            data-testid="source-dir"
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
        <label className="wide">
          Đặt trên Hub dưới thư mục (không bắt buộc)
          <input
            data-testid="source-prefix"
            value={prefix}
            maxLength={200}
            spellCheck={false}
            onChange={(event) => {
              edited();
              setPrefix(event.target.value);
            }}
          />
        </label>
        <div className="actions">
          <button type="button" onClick={() => void onPick()} disabled={busy}>
            Chọn thư mục…
          </button>
          <button type="submit" data-testid="source-preview" disabled={busy || dir.trim() === ''}>
            Xem trước
          </button>
          <button
            type="button"
            data-testid="add-source-close"
            disabled={busy}
            onClick={() => {
              onClose(null);
            }}
          >
            Đóng
          </button>
        </div>
      </form>
      {busy && <p role="status">Đang đọc thư mục trên máy này…</p>}
      <Alert problem={problem} />
      {preview !== null && (
        <Choose
          client={client}
          preview={preview}
          chosen={kind === 'docs' ? preview.files.map((file) => file.rel) : []}
          busy={busy}
          label={(count) => `Tiếp tục với ${String(count)} file`}
          onClose={() => {
            setPreview(null);
          }}
          onChoose={(files, read) => {
            setPicked({ kind, dir, prefix: place, preview, files, read });
          }}
        />
      )}
    </section>
  );
}

function SendTo({
  client,
  overview,
  uplinks,
  reload,
  picked,
  onAddHub,
  onBack,
  onDone,
}: {
  client: DesktopClient;
  overview: Overview;
  uplinks: Uplink[];
  reload: () => Promise<void>;
  picked: Picked;
  onAddHub: () => void;
  onBack: () => void;
  onDone: (note: string) => void;
}) {
  const [bindingId, setBindingId] = useState<string | null>(uplinks[0]?.binding_id ?? null);
  const [hub, setHub] = useState(overview.hubs[0]?.url ?? '');
  const [problem, setProblem] = useState<Problem | null>(null);
  const [busy, setBusy] = useState(false);
  const target = uplinks.find((item) => item.binding_id === bindingId);

  const onSend = async () => {
    if (target === undefined) return;
    setBusy(true);
    const result = await client.addSource(target.binding_id, picked.kind, picked.dir, picked.prefix, {
      branch: picked.preview.branch,
      files: picked.files,
      instructions_read: picked.read,
    });
    setBusy(false);
    if (result.ok) {
      const count = String(picked.files.length);
      onDone(`Đã bắt đầu theo dõi ${count} file cho ${projectText(target)}. Tiến độ ở bảng bên dưới.`);
    } else setProblem(result.problem);
  };

  return (
    <section className="card" aria-labelledby="send-to-heading" data-testid="send-to">
      <h2 id="send-to-heading">Bước 2/2 · Gửi tới project</h2>
      <p>
        <strong>{picked.files.length} file</strong> từ <code>{picked.preview.root}</code>. Vẫn chưa có gì được gửi.
      </p>
      {overview.hubs.length === 0 && (
        <>
          <p>Chưa có Hub tin cậy nào. Hãy thêm Hub trước.</p>
          <button type="button" onClick={onAddHub}>
            Thêm Hub
          </button>
        </>
      )}
      {uplinks.length > 0 && (
        <fieldset>
          <legend>Project nhận nháp</legend>
          {uplinks.map((item) => (
            <label className="check" key={item.binding_id}>
              <input
                type="radio"
                name="uplink"
                value={item.binding_id}
                checked={bindingId === item.binding_id}
                onChange={() => {
                  setBindingId(item.binding_id);
                }}
              />
              {projectText(item)}
            </label>
          ))}
          <label className="check">
            <input
              type="radio"
              name="uplink"
              value="new"
              data-testid="uplink-new"
              checked={bindingId === null}
              onChange={() => {
                setBindingId(null);
              }}
            />
            Project khác, ghép bằng mã
          </label>
        </fieldset>
      )}
      {bindingId === null && overview.hubs.length > 1 && (
        <label>
          Hub
          <select
            data-testid="source-hub"
            value={hub}
            onChange={(event) => {
              setHub(event.target.value);
            }}
          >
            {overview.hubs.map((item) => (
              <option key={item.url}>{item.url}</option>
            ))}
          </select>
        </label>
      )}
      {bindingId === null && hub !== '' && (
        <PairNew
          key={hub}
          client={client}
          hub={hub}
          computer={overview.computer ?? ''}
          start={(projectId, device, code) => client.startSourcePairing(hub, projectId, device, code)}
          how={
            <>
              chọn project và mục đích <strong>Gửi nháp từ thư mục</strong>
            </>
          }
          onReady={async (id) => {
            await reload();
            setBindingId(id);
          }}
          onClose={onBack}
        />
      )}
      {target !== undefined && (
        <>
          <p>
            Từ khi bấm nút dưới đây, các file này được gửi tới <strong>{projectText(target)}</strong> và mỗi lần bạn lưu,
            nháp trên Hub được cập nhật. Không có gì tự công bố.
          </p>
          <div className="actions">
            <button type="button" data-testid="send" disabled={busy} onClick={() => void onSend()}>
              Gửi {picked.files.length} file làm nháp
            </button>
            <button type="button" data-testid="send-back" disabled={busy} onClick={onBack}>
              Quay lại
            </button>
          </div>
        </>
      )}
      <Alert problem={problem} />
    </section>
  );
}
