// One way to call the Hub's REST API from the Web (L04). Same origin only,
// never cached by the browser, CSRF token on every state-changing request.
// Nothing here stores anything in the browser: replies live in React state
// and go away with the page, the sign-out or the project.

import type { FetchLike } from './hub.ts';
import { readCsrf } from './session.ts';

/** What the Hub answered, or that it could not be reached. */
export type Outcome<T> =
  | { ok: true; value: T }
  | { ok: false; status: number; code: string; error: Record<string, unknown> };

export interface Reply {
  status: number;
  etag: string | null;
  location: string | null;
  body: unknown;
}

export interface Api {
  /**
   * `null` when the Hub could not be reached (network error). With `text`,
   * the body of a 200 is the text itself, not JSON.
   */
  call(
    method: string,
    path: string,
    options?: { body?: unknown; headers?: Readonly<Record<string, string>>; text?: boolean },
  ): Promise<Reply | null>;
}

export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

/** The ETag without its quotes, as the Hub's JSON spells it. */
export function unquote(etag: string | null): string | null {
  if (etag === null) return null;
  const match = /^"([^"]*)"$/.exec(etag.trim());
  return match?.[1] ?? null;
}

export const NETWORK = 'network';

/** A failed outcome from a reply (or from no reply at all). */
export function failure<T>(reply: Reply | null): Outcome<T> {
  if (reply === null) return { ok: false, status: 0, code: NETWORK, error: {} };
  const error = isRecord(reply.body) && isRecord(reply.body['error']) ? reply.body['error'] : {};
  const code = typeof error['code'] === 'string' ? error['code'] : 'unavailable';
  return { ok: false, status: reply.status, code, error };
}

const defaultFetch: FetchLike = (input, init) => fetch(input, init);

export function createApi(
  fetchFn: FetchLike = defaultFetch,
  cookie: () => string = () => document.cookie,
): Api {
  return {
    async call(method, path, options = {}) {
      const headers: Record<string, string> = { ...options.headers };
      if (method !== 'GET') {
        const csrf = readCsrf(cookie());
        if (csrf !== null) headers['X-CSRF-Token'] = csrf;
      }
      const init: RequestInit = {
        method,
        cache: 'no-store',
        credentials: 'same-origin',
        headers,
      };
      if (options.body !== undefined) {
        headers['Content-Type'] = 'application/json';
        init.body = JSON.stringify(options.body);
      }
      let response: Response;
      try {
        response = await fetchFn(path, init);
      } catch {
        return null;
      }
      let body: unknown = null;
      if (response.status !== 204 && response.status !== 304) {
        const read: Promise<unknown> = options.text === true && response.status === 200 ? response.text() : response.json();
        body = await read.catch(() => null);
      }
      return {
        status: response.status,
        etag: response.headers.get('ETag'),
        location: response.headers.get('Location'),
        body,
      };
    },
  };
}
