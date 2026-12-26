// Client for the Hub's public status endpoints. Same origin only.

import { type HubStatus, parseBuildInfo, parseReadiness } from '@rag-studio/ui';

export { type BuildInfo, type HubStatus, parseBuildInfo, parseReadiness, type Readiness } from '@rag-studio/ui';

export type FetchLike = (input: string, init?: RequestInit) => Promise<Response>;

const defaultFetch: FetchLike = (input, init) => fetch(input, init);

/**
 * Reads version and readiness from the Hub. Any network or format error is
 * reported as `offline`: the UI never shows stale or invented data.
 */
export async function fetchHubStatus(fetchFn: FetchLike = defaultFetch): Promise<HubStatus> {
  try {
    const versionResponse = await fetchFn('/api/v1/version', { cache: 'no-store' });
    if (!versionResponse.ok) return { kind: 'offline' };
    const build = parseBuildInfo(await versionResponse.json());
    if (build === null) return { kind: 'offline' };

    const readyResponse = await fetchFn('/readyz', { cache: 'no-store' });
    const readiness = parseReadiness(await readyResponse.json()) ?? {
      status: 'not_ready',
      reason: 'unknown',
    };
    return { kind: 'online', build, readiness };
  } catch {
    return { kind: 'offline' };
  }
}
