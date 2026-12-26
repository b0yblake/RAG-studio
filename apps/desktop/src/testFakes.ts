// Test helpers: sample rows and a scripted client. Not used by the app.

import type {
  Binding,
  DesktopClient,
  Overview,
  Problem,
  ProjectStatus,
  Result,
  Source,
  SourceFile,
  SourcePreview,
  Uplink,
} from './client.ts';

export const HUB = 'https://rag.lab.test:8443';
export const P1 = '11111111-aaaa-4aaa-8aaa-aaaaaaaaaaaa';
export const P2 = '22222222-bbbb-4bbb-8bbb-bbbbbbbbbbbb';

export const ok = <T>(value: T): Promise<Result<T>> => Promise.resolve({ ok: true, value });

export function no<T>(code: string, message = ''): Promise<Result<T>> {
  const problem: Problem = { code, message };
  return Promise.resolve({ ok: false, problem });
}

export function binding(over: Partial<Binding> = {}): Binding {
  return {
    binding_id: 'b1',
    hub: HUB,
    hub_trusted: true,
    project_id: P1,
    project_name: 'Thanh toán',
    channel: 'claude_cloud',
    device_label: 'Laptop A',
    expires_at: '2027-01-25T10:00:00Z',
    folders: [],
    ...over,
  };
}

export function overview(over: Partial<Overview> = {}): Overview {
  return {
    version: '0.1.0',
    hubs: [{ url: HUB }],
    bindings: [],
    close_to_tray: false,
    claude_found: true,
    computer: 'A-PC',
    ...over,
  };
}

export function status(over: Partial<ProjectStatus> = {}): ProjectStatus {
  return {
    project_id: P1,
    snapshot: 's1',
    activated_at: '2026-12-26T01:00:00Z',
    fresh: true,
    documents: 3,
    chunks: 9,
    modes: ['keyword'],
    ...over,
  };
}

const BUILD = { product: 'RAG Studio Hub', version: '9.8.7', api_version: 'v1', build_profile: 'release' };
export const ONLINE = { kind: 'online', build: BUILD, readiness: { status: 'ready' } } as const;

/** A client whose every method is refused unless given. */
export function fakeClient(over: Partial<DesktopClient> = {}): DesktopClient {
  const unscripted = () => no<never>('unscripted');
  return {
    overview: () => ok(overview()),
    checkHub: unscripted,
    trustHub: unscripted,
    forgetHub: unscripted,
    hubHealth: () => ok(ONLINE),
    openWeb: unscripted,
    projectStatus: () => ok(status()),
    startPairing: unscripted,
    pairState: () => ok({ state: 'idle' }),
    cancelPairing: () => ok(null),
    previewFolder: unscripted,
    connectFolder: unscripted,
    verifyFolder: unscripted,
    disconnectFolder: unscripted,
    revoke: unscripted,
    chatgptState: unscripted,
    setCloseToTray: unscripted,
    sources: () => ok([]),
    startSourcePairing: unscripted,
    previewSource: unscripted,
    relatedFiles: unscripted,
    addSource: unscripted,
    reviewSource: unscripted,
    agreeSource: unscripted,
    decideSourceFile: unscripted,
    pauseSource: unscripted,
    checkSource: unscripted,
    removeSource: unscripted,
    disconnectSource: unscripted,
    abandonSource: unscripted,
    pickFolder: () => ok(null),
    pickCaFile: () => ok(null),
    quit: () => ok(null),
    ...over,
  };
}

export function file(over: Partial<SourceFile> = {}): SourceFile {
  return {
    rel: 'docs/rag/payment.md',
    path: 'payment.md',
    state: 'drafted',
    why: null,
    changed_here: false,
    draft: 'same',
    published: 'absent',
    ...over,
  };
}

export function source(over: Partial<Source> = {}): Source {
  return {
    phase: 'watching',
    id: 's1',
    kind: 'docs',
    root: 'D:\\work\\kho',
    folder: 'docs/rag',
    prefix: '',
    branch: 'main',
    checked_at: 1_798_250_000,
    files: [file()],
    new_files: [],
    left_out_counts: {},
    ...over,
  } as Source;
}

export function uplink(over: Partial<Uplink> = {}): Uplink {
  return {
    binding_id: 'u1',
    hub: HUB,
    project_id: P1,
    project_name: 'Thanh toán',
    device_label: 'Laptop A',
    expires_at: '2027-01-25T10:00:00Z',
    stopped: false,
    sources: [source()],
    ...over,
  };
}

export function sourcePreview(over: Partial<SourcePreview> = {}): SourcePreview {
  return {
    kind: 'docs',
    root: 'D:\\work\\kho',
    folder: 'docs/rag',
    prefix: '',
    branch: 'main',
    commit: '0123456789abcdef0123456789abcdef01234567',
    files: [
      { rel: 'docs/rag/payment.md', path: 'payment.md', size: 1200 },
      { rel: 'docs/rag/refund.md', path: 'refund.md', size: 800 },
    ],
    left_out: [{ rel: 'docs/rag/.env', folder: false, reason: 'environment' }],
    left_out_counts: { environment: 1 },
    instructions: [],
    graph: 'no_index',
    ...over,
  };
}
