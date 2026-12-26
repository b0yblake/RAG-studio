import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { Outcome } from './api.ts';
import type { IndexClient, IndexOverview, IndexRun, IndexStatus } from './indexApi.ts';
import { IndexPage } from './IndexPage.tsx';
import type { ProjectSummary } from './session.ts';
import { deferred, err, job, network, ok, setVisibility } from './testFakes.ts';

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  cleanup();
  setVisibility('visible');
  vi.useRealTimers();
});

const ADMIN: ProjectSummary = { id: 'p1', name: 'Thanh toán', role: 'project_admin' };
const READER: ProjectSummary = { id: 'p1', name: 'Thanh toán', role: 'reader' };
const OTHER: ProjectSummary = { id: 'p2', name: 'Kho vận', role: 'reader' };

function status(over: Partial<IndexStatus> = {}): IndexStatus {
  return {
    snapshot: 'abcdef0123456789',
    activated_at: '2026-12-25T10:15:00.000Z',
    fresh: true,
    documents: 2,
    chunks: 7,
    modes: ['keyword', 'hybrid'],
    warnings: [],
    ...over,
  };
}

function run(over: Partial<IndexRun> & { id: string }): IndexRun {
  return {
    kind: 'publish',
    state: 'published',
    error_code: null,
    path: 'quy-dinh/doi-soat.md',
    chunks: { total: 100, new: 1, reused: 99, removed: 1 },
    vectors: { created: 1, reused: 99, failures: 0, error_code: null },
    created_at: '2026-12-25T10:15:00.000Z',
    updated_at: '2026-12-25T10:15:02.000Z',
    ...over,
  };
}

function overview(over: Partial<IndexOverview['index']> = {}, runs: IndexRun[] = [run({ id: 'j1' })]): IndexOverview {
  return {
    index: {
      snapshot_id: 'abcdef0123456789',
      activated_at: '2026-12-25T10:15:00.000Z',
      documents: 3,
      chunks: 1107,
      vectors_pending: 0,
      jobs_pending: 0,
      sync_job_id: null,
      ...over,
    },
    runs,
    usage: {
      counted_seconds: 3725,
      tools: [
        { channel: 'internal', tool: 'search', calls: 20, errors: 1, response_bytes: 34567, query_embeddings: 19 },
        { channel: 'web', tool: 'get_chunk', calls: 2, errors: 0, response_bytes: 800, query_embeddings: 0 },
      ],
    },
  };
}

function fake(over: Partial<IndexClient> = {}) {
  return {
    status: vi.fn<IndexClient['status']>(over.status ?? (() => Promise.resolve(ok(status())))),
    overview: vi.fn<IndexClient['overview']>(over.overview ?? (() => Promise.resolve(ok(overview())))),
    sync: vi.fn<IndexClient['sync']>(over.sync ?? (() => Promise.resolve(network()))),
    cancel: vi.fn<IndexClient['cancel']>(over.cancel ?? (() => Promise.resolve(network()))),
  };
}

async function settle() {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(0);
  });
}
async function pass(ms: number) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

async function show(client: IndexClient, projects: ProjectSummary[] = [ADMIN]) {
  const lost = { session: vi.fn(), project: vi.fn() };
  let keys = 0;
  render(
    <IndexPage
      client={client}
      projects={projects}
      pollMs={100}
      newKey={() => {
        keys += 1;
        return `key-${String(keys)}`;
      }}
      onSessionLost={lost.session}
      onProjectLost={lost.project}
    />,
  );
  await settle();
  return lost;
}

const text = (id: string) => screen.getByTestId(id).textContent;
const button = () => screen.getByTestId<HTMLButtonElement>('index-sync');
function cell(row: HTMLElement, name: string): string {
  return row.querySelector(`[data-cell="${name}"]`)?.textContent.trim() ?? 'missing';
}

describe('index page', () => {
  it('shows an admin the scope, the whole project and each run apart', async () => {
    const runs = [
      // The project moved on since this run: its figures are not the totals.
      run({ id: 'j2', kind: 'sync', path: null, chunks: { total: 1006, new: 0, reused: 1006, removed: 0 } }),
      run({
        id: 'j1',
        vectors: { created: 1, reused: 98, failures: 2, error_code: 'inference_failed' },
      }),
      run({ id: 'j0', kind: 'rollback', state: 'failed', error_code: 'blob_missing' }),
    ];
    await show(fake({ overview: () => Promise.resolve(ok(overview({ vectors_pending: 1 }, runs))) }));

    expect(text('status-documents')).toBe('2');
    expect(text('status-chunks')).toBe('7');
    expect(text('status-snapshot')).toBe('abcdef01');
    expect(text('status-activated')).toBe('2026-12-25 10:15 UTC');
    expect(text('status-mode')).toBe('Từ khóa và vector');
    expect(text('total-documents')).toBe('3');
    expect(text('total-chunks')).toBe('1.107');
    expect(text('total-vectors-pending')).toBe('1');
    expect(text('last-sync')).toBe('2026-12-25 10:15 UTC · Xong');

    const rows = screen.getAllByTestId('run');
    expect(rows.map((row) => row.dataset['run'])).toEqual(['j2', 'j1', 'j0']);
    const [sync, publish, failed] = rows as [HTMLElement, HTMLElement, HTMLElement];
    expect(cell(sync, 'scope')).toBe('Cả project');
    expect(cell(sync, 'chunks-reused')).toBe('1.006');
    expect(cell(publish, 'scope')).toBe('quy-dinh/doi-soat.md');
    expect(['chunks-new', 'chunks-reused', 'chunks-removed', 'vectors-created', 'vectors-reused'].map((n) => cell(publish, n))).toEqual(
      ['1', '99', '1', '1', '98'],
    );
    expect(cell(publish, 'errors')).toBe('Tạo vector lỗi 2 lần (inference_failed)');
    expect(cell(failed, 'state')).toBe('Lỗi');
    expect(cell(failed, 'errors')).toBe('blob_missing');

    const [ai, web] = within(screen.getByTestId('usage')).getAllByTestId('usage-row') as [HTMLElement, HTMLElement];
    expect(ai.textContent).toContain('AI nội bộTìm kiếm');
    expect(['calls', 'errors', 'bytes', 'queries'].map((n) => cell(ai, n))).toEqual(['20', '1', '34.567', '19']);
    expect(['calls', 'errors', 'bytes', 'queries'].map((n) => cell(web, n))).toEqual(['2', '0', '800', '0']);
  });

  it('shows a reader the own scope only and never asks for the rest', async () => {
    const client = fake();
    await show(client, [READER]);
    expect(text('status-chunks')).toBe('7');
    expect(screen.queryByTestId('index-sync')).toBeNull();
    expect(screen.queryByTestId('index-totals')).toBeNull();
    expect(screen.queryByTestId('runs')).toBeNull();
    await pass(2000);
    expect(client.overview).not.toHaveBeenCalled();
    expect(client.sync).not.toHaveBeenCalled();
  });

  it.each([
    [['model_unavailable'], 'model embedding chưa sẵn sàng'],
    [['embedding_pending'], 'một số đoạn chưa có vector'],
    [[], 'Hub chưa công bố model embedding'],
  ])('says the index is degraded with keywords only (%j)', async (warnings, reason) => {
    await show(fake({ status: () => Promise.resolve(ok(status({ modes: ['keyword'], warnings }))) }), [READER]);
    expect(text('index-degraded')).toContain('degraded');
    expect(text('index-degraded')).toContain(reason);
    expect(text('status-mode')).toBe('Chỉ từ khóa');
    expect(screen.queryByTestId('index-stale')).toBeNull();
  });

  it('warns about old data while a change is being indexed, and stops after', async () => {
    let fresh = false;
    await show(fake({ status: () => Promise.resolve(ok(status({ fresh }))) }), [READER]);
    expect(text('index-stale')).toContain('Dữ liệu có thể cũ');
    expect(screen.queryByTestId('index-degraded')).toBeNull();
    fresh = true;
    await pass(100);
    expect(screen.queryByTestId('index-stale')).toBeNull();
  });

  it('says so when nothing was ever published', async () => {
    await show(
      fake({
        status: () => Promise.resolve(ok(status({ snapshot: null, activated_at: null, documents: 0, chunks: 0 }))),
        overview: () => Promise.resolve(ok(overview({ snapshot_id: null, documents: 0, chunks: 0, vectors_pending: null }, []))),
      }),
    );
    expect(text('index-empty')).toContain('chưa công bố tài liệu nào');
    expect(text('runs-empty')).toContain('Chưa có đợt');
    expect(text('total-vectors-pending')).toBe('Chưa có model embedding');
  });

  it('sends one sync for a double click and stays locked while it runs', async () => {
    let now = overview();
    const reply = deferred<Outcome<{ jobId: string }>>();
    const client = fake({ overview: () => Promise.resolve(ok(now)), sync: () => reply.promise });
    await show(client);
    const send = button();
    // Same tick: the page has not rendered the lock yet.
    act(() => {
      send.click();
      send.click();
    });
    expect(client.sync.mock.calls).toEqual([['p1', 'key-1']]);
    expect(button().disabled).toBe(true);

    const syncing = run({ id: 'j7', kind: 'sync', state: 'indexing', path: null });
    now = overview({ jobs_pending: 1, sync_job_id: 'j7' }, [syncing]);
    reply.resolve(ok({ jobId: 'j7' }));
    await settle();
    expect(text('sync-note')).toBe('Đang đồng bộ…');
    expect(button().disabled).toBe(true);
    fireEvent.click(button());
    expect(client.sync).toHaveBeenCalledTimes(1);

    now = overview({}, [{ ...syncing, state: 'published', chunks: { total: 1107, new: 0, reused: 1107, removed: 0 } }]);
    await pass(100);
    expect(text('sync-note')).toBe('Đồng bộ xong: 0 đoạn mới, 1.107 đoạn dùng lại.');
    expect(button().disabled).toBe(false);
  });

  it('cancels a run that is still going, once, and only runs that can be', async () => {
    const pending = [
      run({ id: 'j7', kind: 'sync', state: 'indexing', path: null }),
      run({ id: 'j6', kind: 'publish', state: 'queued' }),
      run({ id: 'j5', kind: 'withdraw', state: 'queued' }),
      run({ id: 'j4', kind: 'model', state: 'indexing', path: null }),
      run({ id: 'j3' }),
    ];
    let now = overview({ jobs_pending: 3, sync_job_id: 'j7' }, pending);
    const reply = deferred<Awaited<ReturnType<IndexClient['cancel']>>>();
    const client = fake({ overview: () => Promise.resolve(ok(now)), cancel: () => reply.promise });
    await show(client);
    const row = (id: string) => {
      const found = screen.getAllByTestId('run').find((item) => item.dataset['run'] === id);
      if (found === undefined) throw new Error(`no run ${id}`);
      return within(found);
    };
    const offered = ['j7', 'j6', 'j5', 'j4', 'j3'].filter((id) => row(id).queryByTestId('run-cancel') !== null);
    expect(offered).toEqual(['j7', 'j6']);
    fireEvent.click(row('j7').getByTestId('run-cancel'));
    fireEvent.click(row('j7').getByTestId('run-cancel'));
    expect(client.cancel.mock.calls).toEqual([['p1', 'j7']]);
    expect(row('j6').getByTestId<HTMLButtonElement>('run-cancel').disabled).toBe(true);

    const [first, ...others] = pending;
    if (first === undefined) throw new Error('no run');
    now = overview({ jobs_pending: 2 }, [{ ...first, state: 'cancelled', error_code: 'cancelled_on_request' }, ...others]);
    reply.resolve(ok(job({ id: 'j7', state: 'cancelled' })));
    await settle();
    expect(row('j7').queryByTestId('run-cancel')).toBeNull();
    expect(screen.getAllByTestId('run')[0]?.textContent).toContain('Đã hủy');
    expect(row('j6').getByTestId<HTMLButtonElement>('run-cancel').disabled).toBe(false);
    expect(screen.queryByTestId('cancel-note')).toBeNull();
  });

  it('says when a run finished before it could be cancelled', async () => {
    const pending = overview({ jobs_pending: 1 }, [run({ id: 'j6', state: 'validating' })]);
    let now = pending;
    const client = fake({
      overview: () => Promise.resolve(ok(now)),
      cancel: () => {
        now = overview();
        return Promise.resolve(err(409, 'job_finished'));
      },
    });
    await show(client);
    fireEvent.click(screen.getByTestId('run-cancel'));
    await settle();
    expect(text('cancel-note')).toContain('đã kết thúc trước khi kịp hủy');
    expect(screen.queryByTestId('run-cancel')).toBeNull();
  });

  it('locks the button when someone else started the sync', async () => {
    await show(fake({ overview: () => Promise.resolve(ok(overview({ jobs_pending: 1, sync_job_id: 'j8' }))) }));
    expect(button().disabled).toBe(true);
    expect(button().textContent).toBe('Đang đồng bộ…');
  });

  it('retries a lost reply as the same request, and a new wish as a new one', async () => {
    const replies: Outcome<{ jobId: string }>[] = [
      network(),
      err(503, 'unavailable'),
      ok({ jobId: 'j1' }),
      err(409, 'sync_in_progress'),
      ok({ jobId: 'j1' }),
    ];
    const client = fake({ sync: () => Promise.resolve(replies.shift() ?? network()) });
    await show(client);
    const press = async () => {
      fireEvent.click(button());
      await settle();
    };
    await press();
    expect(text('sync-note')).toContain('Chưa rõ Hub đã nhận');
    await press();
    await press();
    await press();
    expect(text('sync-note')).toContain('một đợt đồng bộ khác');
    await press();
    expect(client.sync.mock.calls.map(([, key]) => key)).toEqual(['key-1', 'key-1', 'key-1', 'key-2', 'key-3']);
  });

  it('hides the figures without a connection and takes them again', async () => {
    let up = false;
    await show(
      fake({
        status: () => Promise.resolve(up ? ok(status()) : network()),
      }),
    );
    expect(text('index-failed')).toContain('Không kết nối được Hub');
    expect(screen.queryByTestId('index-totals')).toBeNull();
    expect(screen.queryByTestId('status-chunks')).toBeNull();
    up = true;
    await pass(100);
    expect(text('status-chunks')).toBe('7');
  });

  it('shows nothing when only the admin part fails', async () => {
    await show(fake({ overview: () => Promise.resolve(err(200, 'bad_reply')) }));
    expect(text('index-failed')).toContain('không đúng dạng');
    expect(screen.queryByTestId('status-chunks')).toBeNull();
  });

  it.each([
    ['status', 401, 'session'],
    ['status', 404, 'project'],
    ['overview', 403, 'project'],
  ] as const)('drops everything when %s answers %d', async (which, code, told) => {
    let refused = false;
    const client = fake({
      status: () => Promise.resolve(refused && which === 'status' ? err(code, 'x') : ok(status())),
      overview: () => Promise.resolve(refused && which === 'overview' ? err(code, 'x') : ok(overview({ jobs_pending: 1 }))),
    });
    const lost = await show(client);
    expect(text('total-documents')).toBe('3');
    refused = true;
    await pass(100);
    expect(screen.queryByTestId('index-totals')).toBeNull();
    expect(screen.queryByTestId('index-status')).toBeNull();
    expect(screen.getByTestId('index-gone')).toBeTruthy();
    expect(lost[told]).toHaveBeenCalled();
    expect(lost[told === 'session' ? 'project' : 'session']).not.toHaveBeenCalled();
  });

  it('never shows a late reply of the project left behind', async () => {
    const slow = deferred<Outcome<IndexStatus>>();
    const client = fake({
      status: (id) => (id === 'p1' ? slow.promise : Promise.resolve(ok(status({ chunks: 42 })))),
    });
    await show(client, [READER, OTHER]);
    fireEvent.change(screen.getByTestId('index-project'), { target: { value: 'p2' } });
    await settle();
    expect(text('status-chunks')).toBe('42');
    slow.resolve(ok(status({ chunks: 999 })));
    await settle();
    expect(text('status-chunks')).toBe('42');
  });

  it('does not act on a late refusal from the project left behind', async () => {
    const slow = deferred<Outcome<IndexStatus>>();
    const lost = await show(fake({ status: (id) => (id === 'p1' ? slow.promise : Promise.resolve(ok(status()))) }), [READER, OTHER]);
    fireEvent.change(screen.getByTestId('index-project'), { target: { value: 'p2' } });
    slow.resolve(err(404, 'not_found'));
    await settle();
    expect(lost.project).not.toHaveBeenCalled();
    expect(text('status-chunks')).toBe('7');
  });

  it('keeps the newer reply when an older one lands after it', async () => {
    const [older, newer] = [deferred<Outcome<IndexStatus>>(), deferred<Outcome<IndexStatus>>()];
    const replies = [older.promise, newer.promise];
    await show(fake({ status: () => replies.shift() ?? Promise.resolve(network()) }), [READER]);
    act(() => {
      setVisibility('visible');
    });
    newer.resolve(ok(status({ chunks: 8 })));
    await settle();
    older.resolve(ok(status({ chunks: 7 })));
    await settle();
    expect(text('status-chunks')).toBe('8');
  });

  it('polls quickly while work is pending, seldom when idle, never when hidden', async () => {
    let pending = 1;
    const client = fake({ overview: () => Promise.resolve(ok(overview({ jobs_pending: pending }))) });
    await show(client);
    expect(client.status).toHaveBeenCalledTimes(1);
    await pass(300);
    expect(client.status).toHaveBeenCalledTimes(4);
    pending = 0;
    await pass(100);
    expect(client.status).toHaveBeenCalledTimes(5);
    await pass(400);
    expect(client.status).toHaveBeenCalledTimes(5);
    await pass(100);
    expect(client.status).toHaveBeenCalledTimes(6);
    act(() => {
      setVisibility('hidden');
    });
    await pass(2000);
    expect(client.status).toHaveBeenCalledTimes(6);
    act(() => {
      setVisibility('visible');
    });
    await settle();
    expect(client.status).toHaveBeenCalledTimes(7);
  });

  it('waits for a slow Hub instead of starting over at every poll', async () => {
    const slow = deferred<Outcome<IndexStatus>>();
    const client = fake({ status: () => slow.promise });
    await show(client, [READER]);
    await pass(1000);
    expect(client.status).toHaveBeenCalledTimes(1);
    slow.resolve(ok(status()));
    await settle();
    expect(text('status-chunks')).toBe('7');
  });

  it('has no text box, no question and no chat (PLAN 4.6)', async () => {
    await show(fake());
    expect(document.querySelectorAll('input, textarea, [contenteditable]').length).toBe(0);
    expect(document.body.textContent).not.toMatch(/chat(?!GPT)|hỏi|câu trả lời|trợ lý/i);
    expect(screen.getAllByRole('button').map((b) => b.textContent)).toEqual(['Đồng bộ ngay']);
  });

  it('says so without a project', async () => {
    const client = fake();
    await show(client, []);
    expect(screen.getByTestId('index-no-project')).toBeTruthy();
    expect(client.status).not.toHaveBeenCalled();
  });
});
