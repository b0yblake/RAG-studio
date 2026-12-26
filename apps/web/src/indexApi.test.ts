import { describe, expect, it } from 'vitest';

import { createApi } from './api.ts';
import { createIndexClient, parseOverview, parseRun, parseStatus } from './indexApi.ts';

const CSRF = 'c'.repeat(64);

interface Call {
  path: string;
  init: RequestInit | undefined;
}

function hub(replies: Response[]) {
  const calls: Call[] = [];
  const fetchFn = (path: string, init?: RequestInit) => {
    calls.push({ path, init });
    const next = replies.shift();
    return next === undefined ? Promise.reject(new Error('no reply scripted')) : Promise.resolve(next);
  };
  return { client: createIndexClient(createApi(fetchFn, () => `rag_csrf=${CSRF}`)), calls };
}

const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });

const STATUS = {
  project_id: 'p1',
  snapshot: 's1',
  activated_at: '2026-12-25T10:00:00.000Z',
  fresh: true,
  documents: 2,
  chunks: 7,
  modes: ['keyword'],
  embedding: null,
  chunker: 'c1',
  contract: 'k1',
  capabilities: ['search.partial'],
  warnings: ['model_unavailable'],
};

const RUN = {
  id: 'j1',
  kind: 'publish',
  state: 'published',
  error_code: null,
  document_id: 'd1',
  path: 'a/b.md',
  model_id: null,
  snapshot_id: 's1',
  chunks: { total: 100, new: 1, reused: 99, removed: 1 },
  vectors: { created: 1, reused: 99, failures: 0, error_code: null },
  created_at: '2026-12-25T10:00:00.000Z',
  updated_at: '2026-12-25T10:00:01.000Z',
};

const OVERVIEW = {
  index: {
    snapshot_id: 's1',
    activated_at: '2026-12-25T10:00:00.000Z',
    documents: 3,
    chunks: 107,
    vectors_pending: null,
    jobs_pending: 0,
    sync_job_id: null,
  },
  runs: [RUN],
  usage: {
    counted_seconds: 61,
    tools: [{ channel: 'internal', tool: 'search', calls: 20, errors: 0, response_bytes: 9000, query_embeddings: 20 }],
  },
};

describe('index API client', () => {
  it('reads the status and the overview of one project', async () => {
    const { client, calls } = hub([json(200, STATUS), json(200, OVERVIEW)]);
    const status = await client.status('p/1');
    expect(status).toEqual({
      ok: true,
      value: {
        snapshot: 's1',
        activated_at: STATUS.activated_at,
        fresh: true,
        documents: 2,
        chunks: 7,
        modes: ['keyword'],
        warnings: ['model_unavailable'],
      },
    });
    const overview = await client.overview('p/1');
    expect(overview.ok && overview.value.runs[0]?.chunks).toEqual({ total: 100, new: 1, reused: 99, removed: 1 });
    expect(overview.ok && overview.value.index.vectors_pending).toBeNull();
    expect(calls.map((call) => call.path)).toEqual(['/api/v1/projects/p%2F1/status', '/api/v1/projects/p%2F1/index-runs']);
    expect(calls.every((call) => call.init?.method === 'GET' && call.init.cache === 'no-store')).toBe(true);
  });

  it('asks for a sync with the key, the CSRF token and no body', async () => {
    const { client, calls } = hub([json(202, { job: { id: 'j9', state: 'queued' } })]);
    expect(await client.sync('p1', 'web-key-1')).toEqual({ ok: true, value: { jobId: 'j9' } });
    const init = calls[0]?.init;
    const headers = init?.headers as Record<string, string>;
    expect(init?.method).toBe('POST');
    expect(headers['Idempotency-Key']).toBe('web-key-1');
    expect(headers['X-CSRF-Token']).toBe(CSRF);
    expect(init?.body).toBeUndefined();
  });

  it('passes the Hub refusal on', async () => {
    const { client } = hub([
      json(409, { error: { code: 'sync_in_progress' } }),
      json(403, { error: { code: 'role_required' } }),
    ]);
    expect(await client.sync('p1', 'k')).toMatchObject({ ok: false, status: 409, code: 'sync_in_progress' });
    expect(await client.overview('p1')).toMatchObject({ ok: false, status: 403, code: 'role_required' });
    expect(await client.status('p1')).toMatchObject({ ok: false, status: 0, code: 'network' });
  });

  it('never turns a missing or odd figure into a number', async () => {
    const { client } = hub([json(200, { ...STATUS, chunks: undefined })]);
    expect(await client.status('p1')).toMatchObject({ ok: false, code: 'bad_reply' });
    expect(parseStatus({ ...STATUS, documents: -1 })).toBeNull();
    expect(parseStatus({ ...STATUS, fresh: 'yes' })).toBeNull();
    expect(parseRun({ ...RUN, chunks: { ...RUN.chunks, reused: '99' } })).toBeNull();
    expect(parseRun({ ...RUN, vectors: { ...RUN.vectors, created: 1.5 } })).toBeNull();
    expect(parseRun({ ...RUN, kind: 'reindex' })).toBeNull();
    expect(parseOverview({ ...OVERVIEW, runs: [RUN, {}] })).toBeNull();
    expect(parseOverview({ ...OVERVIEW, index: { ...OVERVIEW.index, vectors_pending: undefined } })).toBeNull();
    expect(parseOverview({ ...OVERVIEW, usage: { counted_seconds: 1 } })).toBeNull();
  });

  it('cancels one run and reads back its job', async () => {
    const cancelled = { id: 'j1', state: 'cancelled', error_code: 'cancelled_on_request', revision_id: null };
    const { client, calls } = hub([json(200, { job: cancelled, replayed: false }), json(409, { error: { code: 'job_finished' } })]);
    expect(await client.cancel('p1', 'j/1')).toEqual({ ok: true, value: cancelled });
    expect(calls[0]?.path).toBe('/api/v1/projects/p1/jobs/j%2F1/cancel');
    expect(calls[0]?.init?.method).toBe('POST');
    expect(new Headers(calls[0]?.init?.headers).get('X-CSRF-Token')).toBe(CSRF);
    expect(await client.cancel('p1', 'j1')).toMatchObject({ ok: false, status: 409, code: 'job_finished' });
  });
});
