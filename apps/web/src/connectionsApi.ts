// Pairing devices for AI and the cloud channels of a project, over the
// Hub's REST API (L05-T01, ADR 0007). The Web only ever handles the
// one-time code it shows; the device's secrets and tokens never pass
// through the browser. Every reply is checked before it is shown.

import { type Api, type Outcome, type Reply, createApi, failure, isRecord } from './api.ts';

export type PairingState = 'issued' | 'claimed' | 'confirmed' | 'completed' | 'cancelled' | 'expired';
export type BindingStatus = 'pending' | 'active' | 'revoked' | 'expired';

/** A code just issued; `code` is shown once and kept only in page state. */
export interface IssuedPairing {
  id: string;
  code: string;
  project_id: string;
  channel: string;
  device_label: string;
  expires_at: string;
  /** The address the device must use to reach the Hub. */
  hub_url: string;
}

export interface Pairing {
  id: string;
  project_id: string;
  channel: string;
  device_label: string;
  state: PairingState;
  device_name: string | null;
  claim_peer: string | null;
  expires_at: string;
  binding_id: string | null;
}

export interface Binding {
  id: string;
  project_id: string;
  /** `null` when the person can no longer see the project. */
  project_name: string | null;
  channel: string;
  device_label: string;
  device_name: string | null;
  status: BindingStatus;
  created_at: string;
  expires_at: string | null;
  last_used_at: string | null;
  revoked_at: string | null;
}

export interface ChannelsInfo {
  /** Cloud channels open for the project (`internal` is always open). */
  channels: string[];
  /** Cloud channels a project admin may open. */
  available: string[];
}

const PAIRING_STATES: readonly PairingState[] = ['issued', 'claimed', 'confirmed', 'completed', 'cancelled', 'expired'];
const BINDING_STATUSES: readonly BindingStatus[] = ['pending', 'active', 'revoked', 'expired'];

const str = (value: unknown): value is string => typeof value === 'string';
/** `null` stays `null`, absent becomes `null`, anything else is refused. */
const optStr = (value: unknown): string | null | undefined =>
  value === null || value === undefined ? null : str(value) ? value : undefined;
const strings = (value: unknown): string[] | null =>
  Array.isArray(value) && value.every(str) ? [...value] : null;

export function parseIssued(value: unknown): IssuedPairing | null {
  if (!isRecord(value)) return null;
  const { id, code, project_id: project, channel, device_label: label, expires_at: expires, hub_url: hub } = value;
  if (!str(id) || !str(code) || !str(project) || !str(channel) || !str(label) || !str(expires) || !str(hub)) {
    return null;
  }
  if (!/^[0-9A-Z]{5}-[0-9A-Z]{5}$/.test(code)) return null;
  return { id, code, project_id: project, channel, device_label: label, expires_at: expires, hub_url: hub };
}

export function parsePairing(value: unknown): Pairing | null {
  if (!isRecord(value)) return null;
  const { id, project_id: project, channel, device_label: label, state, expires_at: expires } = value;
  const name = optStr(value['device_name']);
  const peer = optStr(value['claim_peer']);
  const binding = optStr(value['binding_id']);
  if (
    !str(id) ||
    !str(project) ||
    !str(channel) ||
    !str(label) ||
    !PAIRING_STATES.includes(state as PairingState) ||
    !str(expires) ||
    name === undefined ||
    peer === undefined ||
    binding === undefined
  ) {
    return null;
  }
  return {
    id,
    project_id: project,
    channel,
    device_label: label,
    state: state as PairingState,
    device_name: name,
    claim_peer: peer,
    expires_at: expires,
    binding_id: binding,
  };
}

export function parseBinding(value: unknown): Binding | null {
  if (!isRecord(value)) return null;
  const { id, project_id: project, channel, device_label: label, status, created_at: created } = value;
  const optional = {
    project_name: optStr(value['project_name']),
    device_name: optStr(value['device_name']),
    expires_at: optStr(value['expires_at']),
    last_used_at: optStr(value['last_used_at']),
    revoked_at: optStr(value['revoked_at']),
  };
  if (
    !str(id) ||
    !str(project) ||
    !str(channel) ||
    !str(label) ||
    !BINDING_STATUSES.includes(status as BindingStatus) ||
    !str(created) ||
    Object.values(optional).includes(undefined)
  ) {
    return null;
  }
  return {
    id,
    project_id: project,
    channel,
    device_label: label,
    status: status as BindingStatus,
    created_at: created,
    project_name: optional.project_name ?? null,
    device_name: optional.device_name ?? null,
    expires_at: optional.expires_at ?? null,
    last_used_at: optional.last_used_at ?? null,
    revoked_at: optional.revoked_at ?? null,
  };
}

export function parseChannels(value: unknown): ChannelsInfo | null {
  if (!isRecord(value)) return null;
  const channels = strings(value['channels']);
  const available = strings(value['available']);
  return channels === null || available === null ? null : { channels, available };
}

export interface ConnectionsClient {
  issue(projectId: string, channel: string, deviceLabel: string): Promise<Outcome<IssuedPairing>>;
  pairing(pairingId: string): Promise<Outcome<Pairing>>;
  confirm(pairingId: string, projectId: string): Promise<Outcome<Binding>>;
  cancel(pairingId: string): Promise<Outcome<Pairing>>;
  bindings(): Promise<Outcome<Binding[]>>;
  revoke(bindingId: string): Promise<Outcome<Binding>>;
  channels(projectId: string): Promise<Outcome<ChannelsInfo>>;
  setChannels(projectId: string, channels: string[]): Promise<Outcome<ChannelsInfo>>;
}

const enc = encodeURIComponent;
const field = (body: unknown, key: string): unknown => (isRecord(body) ? body[key] : undefined);

function parsed<T>(reply: Reply | null, ok: number, parse: (body: unknown) => T | null): Outcome<T> {
  if (reply?.status !== ok) return failure(reply);
  const value = parse(reply.body);
  return value === null ? { ok: false, status: reply.status, code: 'bad_reply', error: {} } : { ok: true, value };
}

export function createConnectionsClient(api: Api = createApi()): ConnectionsClient {
  return {
    async issue(projectId, channel, deviceLabel) {
      const reply = await api.call('POST', '/api/v1/pairings', {
        body: { project_id: projectId, channel, device_label: deviceLabel },
      });
      return parsed(reply, 201, (body) => parseIssued(field(body, 'pairing')));
    },

    async pairing(pairingId) {
      const reply = await api.call('GET', `/api/v1/pairings/${enc(pairingId)}`);
      return parsed(reply, 200, (body) => parsePairing(field(body, 'pairing')));
    },

    async confirm(pairingId, projectId) {
      const reply = await api.call('POST', `/api/v1/pairings/${enc(pairingId)}/confirm`, {
        body: { project_id: projectId },
      });
      return parsed(reply, 201, (body) => parseBinding(field(body, 'binding')));
    },

    async cancel(pairingId) {
      const reply = await api.call('POST', `/api/v1/pairings/${enc(pairingId)}/cancel`);
      return parsed(reply, 200, (body) => parsePairing(field(body, 'pairing')));
    },

    async bindings() {
      const reply = await api.call('GET', '/api/v1/bindings');
      return parsed(reply, 200, (body) => {
        const items = field(body, 'bindings');
        if (!Array.isArray(items)) return null;
        const out: Binding[] = [];
        for (const item of items as unknown[]) {
          const binding = parseBinding(item);
          if (binding === null) return null;
          out.push(binding);
        }
        return out;
      });
    },

    async revoke(bindingId) {
      const reply = await api.call('POST', `/api/v1/bindings/${enc(bindingId)}/revoke`);
      return parsed(reply, 200, (body) => parseBinding(field(body, 'binding')));
    },

    async channels(projectId) {
      const reply = await api.call('GET', `/api/v1/projects/${enc(projectId)}/channels`);
      return parsed(reply, 200, parseChannels);
    },

    async setChannels(projectId, channels) {
      const reply = await api.call('PUT', `/api/v1/projects/${enc(projectId)}/channels`, {
        body: { channels },
      });
      return parsed(reply, 200, parseChannels);
    },
  };
}
