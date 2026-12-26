// What a Hub says about itself on its public status endpoints. Shared by the
// Web app (which asks its own origin) and the desktop app (which asks
// through its Rust side).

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

const REASONS: Readonly<Record<string, string>> = {
  db_starting: 'cơ sở dữ liệu đang khởi động',
  db_unavailable: 'cơ sở dữ liệu chưa sẵn sàng',
  shutting_down: 'Hub đang dừng',
};

export function readinessText(readiness: Readiness): string {
  if (readiness.status === 'ready') return 'Sẵn sàng';
  return `Chưa sẵn sàng: ${REASONS[readiness.reason] ?? readiness.reason}`;
}
