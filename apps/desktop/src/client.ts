// The only way this window reaches anything: the commands of the Rust side
// (src-tauri/src/main.rs), which does every request to a Hub. No fetch, no
// browser storage, no Hub page in this window.

import type { BuildInfo, Readiness } from '@rag-studio/ui';
import { invoke } from '@tauri-apps/api/core';

export interface Problem {
  code: string;
  message: string;
}

export type Result<T> = { ok: true; value: T } | { ok: false; problem: Problem };

export type HubHealth =
  | { kind: 'online'; build: BuildInfo; readiness: Readiness }
  | { kind: 'offline'; problem: Problem };

export interface TrustedHub {
  url: string;
  ca_file?: string;
}

export interface HubReport {
  url: string;
  fingerprints: string[];
  health: HubHealth;
}

export interface Folder {
  dir: string;
  name: string;
  exists: boolean;
}

export interface Binding {
  binding_id: string;
  hub: string;
  hub_trusted: boolean;
  project_id: string;
  project_name: string | null;
  channel: string;
  device_label: string;
  expires_at: string;
  folders: Folder[];
}

export interface Overview {
  version: string;
  hubs: TrustedHub[];
  bindings: Binding[];
  close_to_tray: boolean;
  claude_found: boolean;
  computer: string | null;
}

export interface ProjectStatus {
  project_id: string;
  snapshot: string | null;
  activated_at: string | null;
  fresh: boolean;
  documents: number;
  chunks: number;
  modes: string[];
}

export type PairState =
  | { state: 'idle' }
  | { state: 'claiming' }
  | { state: 'waiting'; device_label: string; channel: string }
  | { state: 'done'; binding_id: string }
  | { state: 'failed'; problem: Problem };

export interface Preview {
  dir: string;
  project_id: string;
  channel: string;
  scope: string;
  exe: string;
  exe_exists: boolean;
  claude: string | null;
  command_line: string;
}

export interface Connected {
  status: 'connected' | 'already_connected' | 'folder_approved';
  dir: string;
  verified?: boolean;
  /** To run by hand when no Claude Code CLI was found. */
  command_line?: string;
}

export interface Verified {
  project_id: string;
  channel: string;
  tools: string[];
  documents: number;
  fresh: boolean;
  elapsed_ms: number;
}

export type ChatGptState =
  | { state: 'off' }
  | { state: 'on'; resource: string }
  | { state: 'unknown'; problem: Problem };

// ------------------------------------------ folders that send drafts ----

export type SourceKind = 'docs' | 'code';

/** What a folder would send. Made on this machine; nothing was sent. */
export interface SourcePreview {
  kind: SourceKind;
  root: string;
  folder: string;
  prefix: string;
  branch: string | null;
  commit: string | null;
  files: { rel: string; path: string; size: number }[];
  left_out: { rel: string; folder: boolean; reason: string }[];
  left_out_counts: Record<string, number>;
  /** What the repository tells AI agents. */
  instructions: { rel: string; text: string }[];
  /** Whether a CodeGraph index is there to ask, and the command to ask with. */
  graph: 'no_index' | 'no_tool' | 'ready';
}

/** Files the chosen code uses that were not chosen. */
export interface Relations {
  related: { rel: string; used_by: string[] }[];
  /** Symbols asked about, out of all in the chosen files. */
  asked: number;
  symbols: number;
  outdated: boolean;
}

export interface Agreed {
  branch: string | null;
  files: string[];
  instructions_read: boolean;
}

/** One side of a file against the text on this machine. */
export type Side = 'absent' | 'same' | 'other';

export type FileState =
  | 'waiting'
  | 'drafted'
  | 'publishing'
  | 'published'
  | 'hub_newer'
  | 'draft_dropped'
  | 'kept_hub'
  | 'conflict'
  | 'refused'
  | 'missing'
  | 'left_out';

export interface SourceFile {
  rel: string;
  path: string | null;
  state: FileState;
  why: string | null;
  changed_here: boolean;
  draft: Side;
  published: Side;
}

export type Phase =
  | { phase: 'starting' | 'checking' | 'watching' | 'paused' | 'stopped' }
  | { phase: 'sending'; done: number; total: number }
  | { phase: 'held'; reason: string }
  | { phase: 'away' | 'unpaired' | 'denied' | 'broken'; code: string };

export type Source = Phase & {
  id: string;
  kind: SourceKind;
  root: string;
  folder: string;
  prefix: string;
  branch: string | null;
  /** Unix time of the last complete look, in seconds. */
  checked_at: number | null;
  files: SourceFile[];
  new_files: { rel: string; path: string; size: number; renamed_from?: string }[];
  left_out_counts: Record<string, number>;
};

/** One uploading credential of this machine and the folders that use it. */
export interface Uplink {
  binding_id: string;
  hub: string;
  project_id: string;
  project_name: string | null;
  device_label: string;
  expires_at: string;
  stopped: boolean;
  sources: Source[];
}

export interface DesktopClient {
  overview(): Promise<Result<Overview>>;
  checkHub(address: string, caFile: string | null): Promise<Result<HubReport>>;
  trustHub(address: string, caFile: string | null): Promise<Result<HubReport>>;
  forgetHub(hub: string): Promise<Result<null>>;
  hubHealth(hub: string): Promise<Result<HubHealth>>;
  openWeb(hub: string): Promise<Result<null>>;
  projectStatus(bindingId: string): Promise<Result<ProjectStatus>>;
  startPairing(hub: string, projectId: string, deviceName: string, code: string): Promise<Result<null>>;
  pairState(): Promise<Result<PairState>>;
  cancelPairing(): Promise<Result<null>>;
  previewFolder(bindingId: string, dir: string, name: string): Promise<Result<Preview>>;
  connectFolder(bindingId: string, dir: string, name: string): Promise<Result<Connected>>;
  verifyFolder(bindingId: string, dir: string): Promise<Result<Verified>>;
  disconnectFolder(bindingId: string, dir: string): Promise<Result<{ binding: string }>>;
  revoke(bindingId: string): Promise<Result<{ hub: string }>>;
  chatgptState(hub: string, projectId: string): Promise<Result<ChatGptState>>;
  setCloseToTray(on: boolean): Promise<Result<null>>;
  sources(): Promise<Result<Uplink[]>>;
  startSourcePairing(hub: string, projectId: string, deviceName: string, code: string): Promise<Result<null>>;
  previewSource(kind: SourceKind, dir: string, prefix: string | null): Promise<Result<SourcePreview>>;
  relatedFiles(root: string, folder: string, files: string[]): Promise<Result<Relations>>;
  addSource(
    bindingId: string,
    kind: SourceKind,
    dir: string,
    prefix: string | null,
    agreed: Agreed,
  ): Promise<Result<string>>;
  reviewSource(sourceId: string): Promise<Result<SourcePreview>>;
  agreeSource(sourceId: string, agreed: Agreed): Promise<Result<null>>;
  decideSourceFile(sourceId: string, rel: string, choice: 'send_mine' | 'keep_hub'): Promise<Result<null>>;
  pauseSource(sourceId: string, paused: boolean): Promise<Result<null>>;
  checkSource(sourceId: string): Promise<Result<null>>;
  removeSource(sourceId: string): Promise<Result<null>>;
  /** `true` when the Hub revoked the credential already. */
  disconnectSource(bindingId: string): Promise<Result<boolean>>;
  abandonSource(bindingId: string): Promise<Result<null>>;
  pickFolder(): Promise<Result<string | null>>;
  pickCaFile(): Promise<Result<string | null>>;
  quit(): Promise<Result<null>>;
}

export function asProblem(error: unknown): Problem {
  if (typeof error === 'object' && error !== null && 'code' in error && 'message' in error) {
    return { code: String(error.code), message: String(error.message) };
  }
  return { code: 'local', message: typeof error === 'string' ? error : 'unexpected error' };
}

async function call<T>(command: string, args: Record<string, unknown> = {}): Promise<Result<T>> {
  try {
    return { ok: true, value: await invoke<T>(command, args) };
  } catch (error) {
    return { ok: false, problem: asProblem(error) };
  }
}

export const client: DesktopClient = {
  overview: () => call('overview'),
  checkHub: (address, caFile) => call('check_hub', { address, caFile }),
  trustHub: (address, caFile) => call('trust_hub', { address, caFile }),
  forgetHub: (hub) => call('forget_hub', { hub }),
  hubHealth: (hub) => call('hub_health', { hub }),
  openWeb: (hub) => call('open_web', { hub }),
  projectStatus: (bindingId) => call('project_status', { bindingId }),
  startPairing: (hub, projectId, deviceName, code) =>
    call('start_pairing', { hub, projectId, deviceName, code }),
  pairState: () => call('pair_state'),
  cancelPairing: () => call('cancel_pairing'),
  previewFolder: (bindingId, dir, name) => call('preview_folder', { bindingId, dir, name }),
  connectFolder: (bindingId, dir, name) => call('connect_folder', { bindingId, dir, name }),
  verifyFolder: (bindingId, dir) => call('verify_folder', { bindingId, dir }),
  disconnectFolder: (bindingId, dir) => call('disconnect_folder', { bindingId, dir }),
  revoke: (bindingId) => call('revoke', { bindingId }),
  chatgptState: (hub, projectId) => call('chatgpt_state', { hub, projectId }),
  setCloseToTray: (on) => call('set_close_to_tray', { on }),
  sources: () => call('sources'),
  startSourcePairing: (hub, projectId, deviceName, code) =>
    call('start_source_pairing', { hub, projectId, deviceName, code }),
  previewSource: (kind, dir, prefix) => call('preview_source', { kind, dir, prefix }),
  relatedFiles: (root, folder, files) => call('related_files', { root, folder, files }),
  addSource: (bindingId, kind, dir, prefix, agreed) => call('add_source', { bindingId, kind, dir, prefix, agreed }),
  reviewSource: (sourceId) => call('review_source', { sourceId }),
  agreeSource: (sourceId, agreed) => call('agree_source', { sourceId, agreed }),
  decideSourceFile: (sourceId, rel, choice) => call('decide_source_file', { sourceId, rel, choice }),
  pauseSource: (sourceId, paused) => call('pause_source', { sourceId, paused }),
  checkSource: (sourceId) => call('check_source', { sourceId }),
  removeSource: (sourceId) => call('remove_source', { sourceId }),
  disconnectSource: (bindingId) => call('disconnect_source', { bindingId }),
  abandonSource: (bindingId) => call('abandon_source', { bindingId }),
  pickFolder: () => call('pick_folder'),
  pickCaFile: () => call('pick_ca_file'),
  quit: () => call('quit'),
};
