// Sign-in, session and project list against the Hub (L02). Same origin
// only; the session cookie is HttpOnly and never read here. State-changing
// requests send the CSRF token from the readable CSRF cookie.

import type { FetchLike } from './hub.ts';

export interface SessionUser {
  id: string;
  login: string;
  display_name: string;
  hub_operator: boolean;
}

export type ProjectRole = 'project_admin' | 'editor' | 'reader';

export interface ProjectSummary {
  id: string;
  name: string;
  role: ProjectRole;
}

export type SessionState =
  | { kind: 'signed_out' }
  | { kind: 'signed_in'; user: SessionUser; projects: ProjectSummary[] }
  | { kind: 'offline' };

export type SignInResult = { ok: true } | { ok: false; code: string };

export interface SessionClient {
  load(): Promise<SessionState>;
  signIn(login: string, password: string): Promise<SignInResult>;
  signOut(): Promise<void>;
}

const CSRF_COOKIES = ['__Host-rag_csrf', 'rag_csrf'];

/** Reads the CSRF token the Hub set at sign-in. */
export function readCsrf(cookie: string): string | null {
  for (const part of cookie.split(';')) {
    const [name, ...rest] = part.trim().split('=');
    if (name !== undefined && CSRF_COOKIES.includes(name)) {
      const value = rest.join('=');
      return /^[0-9a-f]{64}$/.test(value) ? value : null;
    }
  }
  return null;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null;
}

export function parseUser(value: unknown): SessionUser | null {
  if (!isRecord(value)) return null;
  const { id, login, display_name: displayName, hub_operator: hubOperator } = value;
  if (typeof id !== 'string' || typeof login !== 'string' || typeof displayName !== 'string') return null;
  return { id, login, display_name: displayName, hub_operator: hubOperator === true };
}

const ROLES: readonly ProjectRole[] = ['project_admin', 'editor', 'reader'];

export function parseProjects(value: unknown): ProjectSummary[] | null {
  if (!isRecord(value) || !Array.isArray(value['projects'])) return null;
  const projects: ProjectSummary[] = [];
  for (const item of value['projects'] as unknown[]) {
    if (!isRecord(item)) return null;
    const { id, name, role } = item;
    if (typeof id !== 'string' || typeof name !== 'string' || !ROLES.includes(role as ProjectRole)) return null;
    projects.push({ id, name, role: role as ProjectRole });
  }
  return projects;
}

const defaultFetch: FetchLike = (input, init) => fetch(input, init);

export function createSessionClient(
  fetchFn: FetchLike = defaultFetch,
  cookie: () => string = () => document.cookie,
): SessionClient {
  const send = (path: string, init: RequestInit = {}) =>
    fetchFn(path, { cache: 'no-store', credentials: 'same-origin', ...init });

  return {
    async load() {
      try {
        const me = await send('/api/v1/me');
        if (me.status === 401) return { kind: 'signed_out' };
        if (!me.ok) return { kind: 'offline' };
        const user = parseUser(((await me.json()) as Record<string, unknown>)['user']);
        const list = await send('/api/v1/projects');
        if (list.status === 401) return { kind: 'signed_out' };
        const projects = list.ok ? parseProjects(await list.json()) : null;
        if (user === null || projects === null) return { kind: 'offline' };
        return { kind: 'signed_in', user, projects };
      } catch {
        return { kind: 'offline' };
      }
    },

    async signIn(login, password) {
      try {
        const response = await send('/api/v1/auth/login', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ login, password }),
        });
        if (response.ok) return { ok: true };
        const body: unknown = await response.json().catch(() => null);
        const code = isRecord(body) && isRecord(body['error']) ? body['error']['code'] : null;
        return { ok: false, code: typeof code === 'string' ? code : 'unavailable' };
      } catch {
        return { ok: false, code: 'unavailable' };
      }
    },

    async signOut() {
      const csrf = readCsrf(cookie());
      try {
        await send('/api/v1/auth/logout', {
          method: 'POST',
          headers: csrf === null ? {} : { 'X-CSRF-Token': csrf },
        });
      } catch {
        // The next load shows the real state.
      }
    },
  };
}
