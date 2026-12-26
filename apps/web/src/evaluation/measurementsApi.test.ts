import { describe, expect, it } from 'vitest';

import { createApi } from '../api.ts';
import { createMeasurementsClient, parseMeasurements } from './measurementsApi.ts';
import { REPLY } from './reply.fixture.ts';

const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });

function client(reply: Response | null) {
  const paths: string[] = [];
  const fetchFn = (path: string) => {
    paths.push(path);
    return reply === null ? Promise.reject(new Error('offline')) : Promise.resolve(reply);
  };
  return { api: createMeasurementsClient(createApi(fetchFn, () => '')), paths };
}

describe('measurements', () => {
  it('reads one project and keeps every figure as the Hub sent it', async () => {
    const { api, paths } = client(json(200, REPLY));
    const outcome = await api.read('p/1');
    expect(paths).toEqual(['/api/v1/projects/p%2F1/measurements']);
    expect(outcome.ok).toBe(true);
    if (!outcome.ok) return;
    const { answers, ...rest } = REPLY;
    // A status has no mode: the Hub leaves the field out.
    expect(outcome.value).toEqual({ ...rest, answers: answers.map((row) => ({ mode: '', ...row })) });
  });

  it('refuses a reply with a missing or odd figure instead of showing a zero', () => {
    const [first] = REPLY.answers;
    const [failed] = REPLY.failures;
    const [step] = first?.steps ?? [];
    const odd: unknown[] = [
      null,
      [],
      { ...REPLY, counted_seconds: undefined },
      { ...REPLY, recent: -1 },
      { ...REPLY, models: { embedding: 'ready' } },
      { ...REPLY, models: { embedding: 'warm', reranker: 'off' } },
      { ...REPLY, answers: {} },
      { ...REPLY, answers: [{ ...first, calls: '3' }] },
      { ...REPLY, answers: [{ ...first, passages: 1.5 }] },
      { ...REPLY, answers: [{ ...first, notes: { reranked: null } }] },
      { ...REPLY, answers: [{ ...first, statuses: [] }] },
      { ...REPLY, answers: [{ ...first, steps: [] }] },
      { ...REPLY, answers: [{ ...first, steps: [{ ...step, p95_ms: undefined }] }] },
      { ...REPLY, failures: [{ ...failed, code: 7 }] },
      { ...REPLY, failures: undefined },
    ];
    for (const body of odd) expect(parseMeasurements(body), JSON.stringify(body)).toBeNull();
    expect(parseMeasurements(REPLY)).not.toBeNull();
  });

  it('passes on a refusal, a lost connection and an odd reply', async () => {
    const refused = client(json(403, { error: { code: 'role_required' } }));
    expect(await refused.api.read('p1')).toMatchObject({ ok: false, status: 403, code: 'role_required' });
    expect(await client(null).api.read('p1')).toMatchObject({ ok: false, status: 0, code: 'network' });
    expect(await client(json(200, {})).api.read('p1')).toMatchObject({ ok: false, code: 'bad_reply' });
  });
});
