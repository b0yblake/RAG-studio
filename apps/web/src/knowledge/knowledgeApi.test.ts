import { describe, expect, it } from 'vitest';

import { createApi } from '../api.ts';
import { profile, report, revision } from '../testFakes.ts';
import { createKnowledgeClient, parseHistory, parseReport } from './knowledgeApi.ts';
import { TEMPLATES } from './templates.ts';

function hub(reply: () => Response) {
  const calls: { path: string; init: RequestInit | undefined }[] = [];
  const api = createApi(
    (path, init) => {
      calls.push({ path, init });
      return Promise.resolve(reply());
    },
    () => `rag_csrf=${'a'.repeat(64)}`,
  );
  return { client: createKnowledgeClient(api), calls };
}

const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });

const sent = (call: { init: RequestInit | undefined } | undefined) => {
  const headers = new Headers(call?.init?.headers);
  const body = call?.init?.body;
  return {
    method: call?.init?.method,
    match: headers.get('If-Match'),
    csrf: headers.get('X-CSRF-Token') !== null,
    body: typeof body === 'string' ? (JSON.parse(body) as unknown) : undefined,
  };
};

const INPUT = {
  kind: 'business',
  code: 'PAY-RET',
  scope: 'toàn dự án',
  owner_id: null,
  source: 'BB',
  tests: '',
  effective_from: '2027-01-01T00:00:00Z',
  effective_to: null,
  supersedes: 'd0',
  requires: [],
  checked: [],
};

describe('knowledge client', () => {
  it('names what the person saw with If-Match on every decision', async () => {
    const { client, calls } = hub(() => json(200, report()));
    await client.propose('p 1', 'd/1', 'P1', INPUT);
    await client.decide('p1', 'd1', 'P2', { decision: 'reject', reason: 'sai' });
    expect(calls[0]?.path).toBe('/api/v1/projects/p%201/documents/d%2F1/profile');
    expect(sent(calls[0])).toEqual({ method: 'PUT', match: '"P1"', csrf: true, body: INPUT });
    expect(calls[1]?.path).toBe('/api/v1/projects/p1/documents/d1/profile/decision');
    expect(sent(calls[1])).toEqual({ method: 'POST', match: '"P2"', csrf: true, body: { decision: 'reject', reason: 'sai' } });
  });

  it('takes the text of a revision as it is, and an error as an error', async () => {
    const good = hub(() => new Response('# {"a":1}\r\n', { status: 200 }));
    expect(await good.client.revisionText('p1', 'd1', 'r1')).toEqual({ ok: true, value: '# {"a":1}\r\n' });
    expect(good.calls[0]?.path).toBe('/api/v1/projects/p1/documents/d1/revisions/r1/source');
    const bad = hub(() => json(404, { error: { code: 'not_found' } }));
    expect(await bad.client.revisionText('p1', 'd1', 'r1')).toMatchObject({ ok: false, code: 'not_found' });
  });

  it('gives up a draft only when it is named', async () => {
    const made = { draft: { id: 'x', document_id: 'd1', base_revision_id: 'r2', etag: 'e', state: 'open', source: 'web', restored_from: 'r1' } };
    const { client, calls } = hub(() => json(201, made));
    expect(await client.restore('p1', 'd1', 'r1', null)).toMatchObject({ ok: true, value: { restored_from: 'r1' } });
    await client.restore('p1', 'd1', 'r1', 'mine');
    expect(sent(calls[0]).body).toEqual({ from_revision_id: 'r1' });
    expect(sent(calls[1]).body).toEqual({ from_revision_id: 'r1', discard_draft: 'mine' });
  });

  it('lists only active members to hand a document to', async () => {
    const member = (id: string, status: string) => ({ user_id: id, login: id, display_name: `Tên ${id}`, role: 'editor', status });
    const { client } = hub(() => json(200, { members: [member('a', 'active'), member('b', 'disabled')] }));
    expect(await client.members('p1')).toEqual({ ok: true, value: [{ id: 'a', name: 'Tên a' }] });
  });

  it('treats a reply it cannot read as no answer', () => {
    const full = report({
      approved: profile({ supersedes: { id: 'd0', path: 'cu.md' }, checked: [{ id: 'd2', path: 'b.md', revision_id: 'r', current: false }] }),
      standing: 'replaced',
      replaced_by: { id: 'd3', path: 'moi.md', from: '2027-01-01T00:00:00Z', published: true },
    });
    expect(parseReport(JSON.parse(JSON.stringify(full)))).toEqual(full);
    for (const broken of [
      { ...full, standing: 'forever' },
      { ...full, etag: 1 },
      { ...full, approved: { ...full.approved, owner: null } },
      { ...full, approved: { ...full.approved, requires: [{ id: 'x' }] } },
      { ...full, replaced_by: { id: 'd3', path: 'moi.md' } },
      null,
    ]) {
      expect(parseReport(broken)).toBeNull();
    }
    const history = { head_revision_id: 'r2', revisions: [revision(2), revision(1)], total: 2 };
    expect(parseHistory(history)).toEqual({ head: 'r2', revisions: history.revisions, total: 2 });
    expect(parseHistory({ ...history, revisions: [{ ...revision(1), number: '1' }] })).toBeNull();
  });

  it('has a template for each kind, with a title and no commands for an AI', () => {
    expect(TEMPLATES.map((template) => template.kind)).toEqual(['business', 'api', 'adr', 'bug', 'uat']);
    for (const { text } of TEMPLATES) {
      expect(text).toMatch(/^# \S/);
      expect(text).not.toContain('\r');
      expect(text).not.toMatch(/<!--|https?:\/\//);
    }
  });
});
