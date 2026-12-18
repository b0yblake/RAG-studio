import { describe, expect, it } from 'vitest';

import { type FetchLike, fetchHubStatus, parseBuildInfo, parseReadiness } from './hub.ts';

const BUILD = { product: 'RAG Studio Hub', version: '0.1.0', api_version: 'v1', build_profile: 'release' };

function fakeFetch(routes: Record<string, { status: number; body: unknown }>): FetchLike {
  return (input) => {
    const route = routes[input];
    if (route === undefined) return Promise.reject(new TypeError(`no route ${input}`));
    return Promise.resolve(new Response(JSON.stringify(route.body), { status: route.status }));
  };
}

describe('fetchHubStatus', () => {
  it('reports version and ready state from the Hub', async () => {
    const status = await fetchHubStatus(
      fakeFetch({
        '/api/v1/version': { status: 200, body: BUILD },
        '/readyz': { status: 200, body: { status: 'ready' } },
      }),
    );
    expect(status).toEqual({ kind: 'online', build: BUILD, readiness: { status: 'ready' } });
  });

  it('keeps the not-ready reason when readiness is 503', async () => {
    const status = await fetchHubStatus(
      fakeFetch({
        '/api/v1/version': { status: 200, body: BUILD },
        '/readyz': { status: 503, body: { status: 'not_ready', reason: 'db_starting' } },
      }),
    );
    expect(status).toEqual({
      kind: 'online',
      build: BUILD,
      readiness: { status: 'not_ready', reason: 'db_starting' },
    });
  });

  it('is offline when the network fails', async () => {
    const status = await fetchHubStatus(() => Promise.reject(new TypeError('network down')));
    expect(status).toEqual({ kind: 'offline' });
  });

  it('is offline when the version endpoint fails', async () => {
    const status = await fetchHubStatus(
      fakeFetch({ '/api/v1/version': { status: 404, body: { error: { code: 'not_found' } } } }),
    );
    expect(status).toEqual({ kind: 'offline' });
  });

  it('is offline when the payload has the wrong shape', async () => {
    const status = await fetchHubStatus(
      fakeFetch({ '/api/v1/version': { status: 200, body: { version: 1 } } }),
    );
    expect(status).toEqual({ kind: 'offline' });
  });
});

describe('parsers', () => {
  it('reject incomplete build info', () => {
    expect(parseBuildInfo({ ...BUILD, version: '' })).toBeNull();
    expect(parseBuildInfo(null)).toBeNull();
    expect(parseBuildInfo(BUILD)).toEqual(BUILD);
  });

  it('read readiness values', () => {
    expect(parseReadiness({ status: 'ready' })).toEqual({ status: 'ready' });
    expect(parseReadiness({ status: 'not_ready' })).toEqual({ status: 'not_ready', reason: 'unknown' });
    expect(parseReadiness({ status: 'maybe' })).toBeNull();
  });
});
