import { describe, expect, it } from 'vitest';

import { createApi } from './api.ts';
import { createModelsClient, parseLoaded, parseModel } from './modelsApi.ts';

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
  return { client: createModelsClient(createApi(fetchFn, () => `rag_csrf=${CSRF}`)), calls };
}

const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });

const MODEL = {
  id: 'm3bdb4b7d354707c6eb30b6e2592053c',
  name: 'multilingual-e5-small',
  state: 'active',
  fingerprint: '3bdb'.repeat(16),
  dimensions: 384,
  max_tokens: 512,
  pooling: 'mean',
  query_prefix: 'query: ',
  passage_prefix: 'passage: ',
  license: 'MIT',
  source: 'test',
  revision: '614241f6',
  runtime_version: '1.31.0',
  imported_at: '2026-12-24T13:36:09Z',
  published_at: '2026-12-24T13:36:20Z',
  retired_at: null,
};

const READY = {
  state: 'ready',
  model_id: MODEL.id,
  error_code: null,
  probe: { dimensions: 384, related: 0.91, unrelated: 0.81 },
  modes: ['keyword', 'hybrid'],
};

const RERANKER = {
  id: 'rc06791b6b7964c6320a2e4fe2347966',
  name: 'bge-reranker-v2-m3-int8',
  state: 'active',
  max_tokens: 512,
  min_best: -2.5,
  min_each: -7,
  license: 'Apache-2.0',
  source: 'test',
  base_model: 'test',
  revision: '6f5ff652',
  runtime_version: '1.31.0',
  imported_at: '2026-12-25T07:36:09Z',
  published_at: '2026-12-25T07:36:20Z',
  retired_at: null,
};

const RERANKING = {
  state: 'ready',
  reranker_id: RERANKER.id,
  error_code: null,
  probe: { pairs: 4, worst_difference: 0.68 },
  budget_ms: 2200,
  questions: 7,
  timeouts: 1,
  busy: 0,
  failures: 0,
};

const LIST = { models: [MODEL], loaded: READY, rerankers: [RERANKER], reranking: RERANKING };

describe('modelsApi', () => {
  it('parses the model list and what the Hub has loaded', async () => {
    const { client, calls } = hub([json(200, LIST)]);
    const outcome = await client.list();
    expect(outcome.ok && outcome.value.models[0]?.dimensions).toBe(384);
    expect(outcome.ok && outcome.value.loaded.probe?.related).toBe(0.91);
    expect(outcome.ok && outcome.value.rerankers[0]?.name).toBe('bge-reranker-v2-m3-int8');
    expect(outcome.ok && outcome.value.reranking.timeouts).toBe(1);
    expect(calls[0]?.path).toBe('/api/v1/admin/models');
    expect(calls[0]?.init?.method).toBe('GET');
  });

  it('publishes and retires with the CSRF token', async () => {
    const { client, calls } = hub([
      json(200, { model: MODEL, loaded: READY }),
      json(200, { model: { ...MODEL, state: 'retired' }, loaded: { ...READY, state: 'off', model_id: null, probe: null, modes: ['keyword'] } }),
    ]);
    const published = await client.publish(MODEL.id);
    expect(published.ok && published.value.model.state).toBe('active');
    const retired = await client.retire(MODEL.id);
    expect(retired.ok && retired.value.loaded.state).toBe('off');
    expect(calls.map((c) => [c.init?.method, c.path])).toEqual([
      ['POST', `/api/v1/admin/models/${MODEL.id}/publish`],
      ['POST', `/api/v1/admin/models/${MODEL.id}/retire`],
    ]);
    expect(new Headers(calls[0]?.init?.headers).get('X-CSRF-Token')).toBe(CSRF);
  });

  it('publishes and retires a reranker with the CSRF token', async () => {
    const { client, calls } = hub([
      json(200, { reranker: RERANKER, reranking: RERANKING }),
      json(200, { reranker: { ...RERANKER, state: 'retired' }, reranking: { ...RERANKING, state: 'off', reranker_id: null } }),
    ]);
    const published = await client.publishReranker(RERANKER.id);
    expect(published.ok && published.value.reranking.state).toBe('ready');
    const retired = await client.retireReranker(RERANKER.id);
    expect(retired.ok && retired.value.reranker.state).toBe('retired');
    expect(calls.map((c) => [c.init?.method, c.path])).toEqual([
      ['POST', `/api/v1/admin/rerankers/${RERANKER.id}/publish`],
      ['POST', `/api/v1/admin/rerankers/${RERANKER.id}/retire`],
    ]);
    expect(new Headers(calls[0]?.init?.headers).get('X-CSRF-Token')).toBe(CSRF);
  });

  it('passes the Hub error code through', async () => {
    const { client } = hub([json(422, { error: { code: 'hash_mismatch', message: 'x' }, request_id: 'r' })]);
    const outcome = await client.publish(MODEL.id);
    expect(outcome).toMatchObject({ ok: false, status: 422, code: 'hash_mismatch' });
  });

  it('refuses replies it cannot check', async () => {
    const { client } = hub([
      json(200, { ...LIST, models: [{ ...MODEL, dimensions: '384' }] }),
      json(200, { ...LIST, rerankers: [{ ...RERANKER, state: 'deleted' }] }),
      json(200, { ...LIST, reranking: { ...RERANKING, timeouts: '1' } }),
    ]);
    for (let i = 0; i < 3; i += 1) expect(await client.list()).toMatchObject({ ok: false, code: 'bad_reply' });
    expect(parseModel({ ...MODEL, state: 'deleted' })).toBeNull();
    expect(parseLoaded({ ...READY, state: 'maybe' })).toBeNull();
    expect(parseLoaded({ ...READY, probe: { dimensions: 384 } })).toBeNull();
    expect(parseLoaded({ ...READY, modes: [1] })).toBeNull();
  });
});
