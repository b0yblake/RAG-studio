import { describe, expect, it } from 'vitest';

import type { FetchLike } from './hub.ts';
import { createSessionClient, parseProjects, readCsrf } from './session.ts';

const USER = { id: 'u1', login: 'alice', display_name: 'Alice', hub_operator: false };
const CSRF = 'a'.repeat(64);

interface Call {
  input: string;
  init: RequestInit | undefined;
}

function recordingFetch(routes: Record<string, { status: number; body?: unknown }>): { fetch: FetchLike; calls: Call[] } {
  const calls: Call[] = [];
  const fetchFn: FetchLike = (input, init) => {
    calls.push({ input, init });
    const route = routes[input];
    if (route === undefined) return Promise.reject(new TypeError(`no route ${input}`));
    const body = route.body === undefined ? null : JSON.stringify(route.body);
    return Promise.resolve(new Response(body, { status: route.status }));
  };
  return { fetch: fetchFn, calls };
}

describe('session client', () => {
  it('reports signed out when the Hub answers 401', async () => {
    const { fetch } = recordingFetch({ '/api/v1/me': { status: 401, body: { error: { code: 'unauthenticated' } } } });
    expect(await createSessionClient(fetch, () => '').load()).toEqual({ kind: 'signed_out' });
  });

  it('loads the user and only the projects the Hub returns', async () => {
    const { fetch } = recordingFetch({
      '/api/v1/me': { status: 200, body: { user: USER } },
      '/api/v1/projects': { status: 200, body: { projects: [{ id: 'p1', name: 'Kho A', role: 'reader', policy_rev: 3 }] } },
    });
    expect(await createSessionClient(fetch, () => '').load()).toEqual({
      kind: 'signed_in',
      user: USER,
      projects: [{ id: 'p1', name: 'Kho A', role: 'reader' }],
    });
  });

  it('is offline instead of showing stale data when the Hub fails', async () => {
    const failing = recordingFetch({ '/api/v1/me': { status: 503, body: { error: { code: 'unavailable' } } } });
    expect(await createSessionClient(failing.fetch, () => '').load()).toEqual({ kind: 'offline' });
    const broken = recordingFetch({});
    expect(await createSessionClient(broken.fetch, () => '').load()).toEqual({ kind: 'offline' });
  });

  it('signs in with a same-origin JSON POST and reports the error code on failure', async () => {
    const ok = recordingFetch({ '/api/v1/auth/login': { status: 200, body: { user: USER, csrf_token: CSRF } } });
    expect(await createSessionClient(ok.fetch, () => '').signIn('alice', 'secret passphrase 01')).toEqual({ ok: true });
    const call = ok.calls[0];
    expect(call?.init?.method).toBe('POST');
    expect(call?.init?.credentials).toBe('same-origin');
    const body = call?.init?.body;
    expect(JSON.parse(typeof body === 'string' ? body : '')).toEqual({ login: 'alice', password: 'secret passphrase 01' });

    const denied = recordingFetch({ '/api/v1/auth/login': { status: 401, body: { error: { code: 'invalid_credentials' } } } });
    expect(await createSessionClient(denied.fetch, () => '').signIn('alice', 'x')).toEqual({
      ok: false,
      code: 'invalid_credentials',
    });
  });

  it('signs out with the CSRF token from the cookie', async () => {
    const { fetch, calls } = recordingFetch({ '/api/v1/auth/logout': { status: 204 } });
    await createSessionClient(fetch, () => `theme=dark; rag_csrf=${CSRF}`).signOut();
    expect(calls[0]?.init?.method).toBe('POST');
    expect(calls[0]?.init?.headers).toEqual({ 'X-CSRF-Token': CSRF });
  });
});

describe('session parsers', () => {
  it('reads only well-formed CSRF cookies', () => {
    expect(readCsrf(`__Host-rag_csrf=${CSRF}`)).toBe(CSRF);
    expect(readCsrf(`a=b; rag_csrf=${CSRF}`)).toBe(CSRF);
    expect(readCsrf('rag_csrf=not-a-token')).toBeNull();
    expect(readCsrf('rag_session=abc')).toBeNull();
  });

  it('rejects project lists with unknown roles', () => {
    expect(parseProjects({ projects: [{ id: 'p', name: 'n', role: 'owner' }] })).toBeNull();
    expect(parseProjects({ projects: [] })).toEqual([]);
    expect(parseProjects({})).toBeNull();
  });
});
