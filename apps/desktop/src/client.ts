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
  pickFolder: () => call('pick_folder'),
  pickCaFile: () => call('pick_ca_file'),
  quit: () => call('quit'),
};
