// Client for the Hub's public status endpoints. Same origin only.

export interface BuildInfo {
  product: string;
  version: string;
  api_version: string;
  build_profile: string;
}

export type Readiness =
  | { status: 'ready' }
  | { status: 'not_ready'; reason: string };

export type HubStatus =
  | { kind: 'online'; build: BuildInfo; readiness: Readiness }
  | { kind: 'offline' };

export type FetchLike = (input: string, init?: RequestInit) => Promise<Response>;

const defaultFetch: FetchLike = (input, init) => fetch(input, init);

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null;
}

function stringField(record: Record<string, unknown>, key: string): string | null {
  const value = record[key];
  return typeof value === 'string' && value.length > 0 ? value : null;
}

export function parseBuildInfo(value: unknown): BuildInfo | null {
  if (!isRecord(value)) return null;
  const product = stringField(value, 'product');
  const version = stringField(value, 'version');
  const apiVersion = stringField(value, 'api_version');
  const buildProfile = stringField(value, 'build_profile');
  if (product === null || version === null || apiVersion === null || buildProfile === null) {
    return null;
  }
  return { product, version, api_version: apiVersion, build_profile: buildProfile };
}

export function parseReadiness(value: unknown): Readiness | null {
  if (!isRecord(value)) return null;
  const status = value['status'];
  if (status === 'ready') return { status: 'ready' };
  if (status === 'not_ready') {
    return { status: 'not_ready', reason: stringField(value, 'reason') ?? 'unknown' };
  }
  return null;
}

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
