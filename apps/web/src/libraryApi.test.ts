import { describe, expect, it } from 'vitest';

import { createApi } from './api.ts';
import { createLibraryClient, parseLibrary, parseSearch } from './libraryApi.ts';

const CSRF = 'a'.repeat(64);

interface Call {
  path: string;
  init: RequestInit | undefined;
}

function hub(replies: (Response | Error)[]) {
  const calls: Call[] = [];
  const fetchFn = (path: string, init?: RequestInit) => {
    calls.push({ path, init });
    const next = replies.shift();
    if (next === undefined) return Promise.reject(new Error('no reply scripted'));
    return next instanceof Error ? Promise.reject(next) : Promise.resolve(next);
  };
  const client = createLibraryClient(createApi(fetchFn, () => `rag_csrf=${CSRF}`));
  return { client, calls };
}

const json = (status: number, body: unknown, headers: Record<string, string> = {}) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json', ...headers } });

const header = (call: Call | undefined, name: string) => new Headers(call?.init?.headers).get(name);

const LIBRARY = {
  project_id: 'p1',
  role: 'editor',
  can_create: true,
  documents: [
    {
      id: 'd1',
      project_id: 'p1',
      path: 'business/payment.md',
      media_type: 'text/markdown',
      restricted: false,
      state: 'active',
      etag: 'e1',
      head: { revision_id: 'r1', author_id: 'u1', sha256: 'x', size: 3, published_at: '2026-12-19T10:00:00Z', source: 'web' },
      created_at: '2026-12-19T10:00:00Z',
      updated_at: '2026-12-19T10:00:00Z',
      head_author_name: 'A',
      can_write: true,
      can_withdraw: false,
      my_draft: {
        draft: { id: 'dr1', document_id: 'd1', base_revision_id: 'r1', author_id: 'u1', sha256: 'y', size: 3, etag: 'de1', state: 'open', created_at: 'x', updated_at: 'x', source: 'sync', git: { commit: '0123456789abcdef', modified: true } },
        job: { id: 'j1', kind: 'publish', state: 'conflict', document_id: 'd1', draft_id: 'dr1', base_revision_id: 'r1', revision_id: null, snapshot_id: null, error_code: 'base_changed', attempt: 1, created_at: 'x', updated_at: 'x' },
      },
    },
  ],
};

describe('library client', () => {
  it('reads the library and asks "anything new?" with its ETag', async () => {
    const { client, calls } = hub([
      json(200, LIBRARY, { ETag: '"Labc"' }),
      new Response(null, { status: 304, headers: { ETag: '"Labc"' } }),
    ]);
    const first = await client.list('p1');
    expect(first.kind).toBe('ok');
    if (first.kind !== 'ok') return;
    expect(first.etag).toBe('Labc');
    expect(first.library.documents[0]?.my_draft?.job?.state).toBe('conflict');
    expect(await client.list('p1', first.etag)).toEqual({ kind: 'unchanged' });
    expect(calls[0]?.path).toBe('/api/v1/projects/p1/documents');
    expect(header(calls[0], 'If-None-Match')).toBeNull();
    expect(header(calls[1], 'If-None-Match')).toBe('"Labc"');
    expect(calls[1]?.init?.cache).toBe('no-store');
  });

  it('maps sign-out, lost access, errors and bad replies without inventing data', async () => {
    const { client } = hub([
      json(401, { error: { code: 'unauthenticated' } }),
      json(404, { error: { code: 'not_found' } }),
      json(503, { error: { code: 'unavailable' } }),
      json(200, { ...LIBRARY, role: 'owner' }),
      new Error('offline'),
    ]);
    expect(await client.list('p1')).toEqual({ kind: 'signed_out' });
    expect(await client.list('p1')).toEqual({ kind: 'gone' });
    expect(await client.list('p1')).toEqual({ kind: 'offline' });
    expect(await client.list('p1')).toEqual({ kind: 'offline' });
    expect(await client.list('p1')).toEqual({ kind: 'offline' });
  });

  it('saves with If-Match and publishes with If-Match, Idempotency-Key and CSRF', async () => {
    const draft = { id: 'dr1', document_id: 'd1', base_revision_id: 'r1', etag: 'de2', state: 'open', source: 'web' };
    const { client, calls } = hub([
      json(200, { draft }),
      json(202, { job: { id: 'j1', state: 'queued', error_code: null, revision_id: null } }, { Location: '/x' }),
      json(409, { error: { code: 'base_changed', head_revision_id: 'r2' } }),
    ]);
    const saved = await client.saveDraft('p1', 'dr1', 'de1', 'nội dung');
    expect(saved).toEqual({ ok: true, value: { ...draft, git: null, restored_from: null } });
    expect(calls[0]?.init?.method).toBe('PUT');
    expect(header(calls[0], 'If-Match')).toBe('"de1"');
    expect(header(calls[0], 'X-CSRF-Token')).toBe(CSRF);
    expect(calls[0]?.init?.body).toBe(JSON.stringify({ content: 'nội dung' }));

    const request = { documentEtag: 'e1', draftId: 'dr1', baseRevisionId: 'r1', key: 'web-key-0001' };
    const accepted = await client.publish('p1', 'd1', request);
    expect(accepted.ok && accepted.value.job.state).toBe('queued');
    expect(header(calls[1], 'If-Match')).toBe('"e1"');
    expect(header(calls[1], 'Idempotency-Key')).toBe('web-key-0001');
    expect(calls[1]?.init?.body).toBe(JSON.stringify({ draft_id: 'dr1', base_revision_id: 'r1' }));

    const conflict = await client.publish('p1', 'd1', request);
    expect(conflict).toMatchObject({ ok: false, status: 409, code: 'base_changed', error: { head_revision_id: 'r2' } });
  });

  it('reports a network error as such, so the editor keeps the text', async () => {
    const { client } = hub([new Error('offline')]);
    expect(await client.saveDraft('p1', 'dr1', 'de1', 'x')).toEqual({ ok: false, status: 0, code: 'network', error: {} });
  });

  it('never sends a CSRF token on reads', async () => {
    const { client, calls } = hub([json(200, { document: LIBRARY.documents[0], content: 'abc' })]);
    const opened = await client.open('p1', 'd1');
    expect(opened.ok && opened.value.content).toBe('abc');
    expect(header(calls[0], 'X-CSRF-Token')).toBeNull();
  });
});

describe('parsers', () => {
  it('reject rows with missing permissions or unknown roles', () => {
    expect(parseLibrary(LIBRARY)).not.toBeNull();
    const [doc] = LIBRARY.documents;
    expect(parseLibrary({ ...LIBRARY, documents: [{ ...doc, can_write: 'yes' }] })).toBeNull();
    expect(parseLibrary({ ...LIBRARY, role: 'superuser' })).toBeNull();
  });

  it('read where a text came from', () => {
    const [doc] = parseLibrary(LIBRARY)?.documents ?? [];
    expect(doc?.head).toMatchObject({ source: 'web', git: null });
    expect(doc?.my_draft?.draft).toMatchObject({ source: 'sync', git: { commit: '0123456789abcdef', modified: true } });
    const [raw] = LIBRARY.documents;
    const from = (origin: object) => ({ ...LIBRARY, documents: [{ ...raw, head: { ...raw?.head, ...origin } }] });
    expect(parseLibrary(from({ git: { commit: 'abc' } }))?.documents[0]?.head?.git).toEqual({ commit: 'abc', modified: null });
    for (const origin of [{ source: 4 }, { git: 'abc' }, { git: { commit: 1 } }, { git: { commit: 'a', modified: 'no' } }]) {
      expect(parseLibrary(from(origin))).toBeNull();
    }
  });

  it('read search hits with their locator', () => {
    const reply = {
      snapshot: 's1',
      warnings: [],
      hits: [
        { doc_id: 'd1', revision: 'r1', path: 'a.md', heading: 'H', excerpt: 'x', locator: { line_start: 3, line_end: 4 } },
      ],
    };
    expect(parseSearch(reply)?.hits[0]).toMatchObject({ line_start: 3, line_end: 4 });
    expect(parseSearch({ ...reply, hits: [{ ...reply.hits[0], locator: null }] })).toBeNull();
  });
});
