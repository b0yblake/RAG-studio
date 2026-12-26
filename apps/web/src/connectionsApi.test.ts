import { describe, expect, it } from 'vitest';

import { createApi } from './api.ts';
import {
  createConnectionsClient,
  parseAiClients,
  parseBinding,
  parseIssued,
  parsePairing,
} from './connectionsApi.ts';

const CSRF = 'b'.repeat(64);

interface Call {
  path: string;
  init: RequestInit | undefined;
}

function hub(replies: (Response | Error)[]) {
  const calls: Call[] = [];
  const fetchFn = (path: string, init?: RequestInit) => {
    calls.push({ path, init });
    const next = replies.shift();
    if (next === undefined) return Promise.reject(new Error('no reply scripted'));
    return next instanceof Error ? Promise.reject(next) : Promise.resolve(next);
  };
  const client = createConnectionsClient(createApi(fetchFn, () => `rag_csrf=${CSRF}`));
  return { client, calls };
}

const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });

const header = (call: Call | undefined, name: string) => new Headers(call?.init?.headers).get(name);
const sent = (call: Call | undefined): unknown => {
  const body = call?.init?.body;
  return typeof body === 'string' ? JSON.parse(body) : null;
};

const ISSUED = {
  id: 'pr1',
  code: 'AB2CD-3EF4G',
  project_id: 'p1',
  channel: 'internal',
  purpose: 'read',
  device_label: 'Laptop B',
  state: 'issued',
  expires_at: '2026-12-19T10:05:00Z',
  hub_url: 'https://hub.lab.internal:8443',
};

const BINDING = {
  id: 'b1',
  kind: 'device',
  project_id: 'p1',
  project_name: 'Thanh toán',
  channel: 'internal',
  purpose: 'read',
  device_label: 'Laptop B',
  device_name: 'B-PC',
  status: 'active',
  created_at: '2026-12-19T10:00:00Z',
  expires_at: '2027-01-18T10:00:00Z',
  last_used_at: null,
};

const CLIENTS = {
  enabled: true,
  mcp_url: 'https://hub.lab.internal:8443/mcp/projects/p1',
  identity_linked: true,
  clients: [
    { id: 'c-1', label: 'ChatGPT', channel: 'chatgpt', channel_open: true, permission: { ...BINDING, kind: 'client' } },
    { id: 'c-2', label: 'Claude', channel: 'claude_cloud', channel_open: false },
  ],
};

describe('connections client', () => {
  it('asks for a code with the project, channel and label, sending the CSRF token', async () => {
    const { client, calls } = hub([json(201, { pairing: ISSUED })]);
    const issued = await client.issue('p1', 'read', 'internal', 'Laptop B');
    expect(issued).toMatchObject({
      ok: true,
      value: { id: 'pr1', code: 'AB2CD-3EF4G', project_id: 'p1', hub_url: 'https://hub.lab.internal:8443' },
    });
    expect(calls[0]?.path).toBe('/api/v1/pairings');
    expect(calls[0]?.init?.method).toBe('POST');
    expect(header(calls[0], 'X-CSRF-Token')).toBe(CSRF);
    expect(sent(calls[0])).toEqual({ project_id: 'p1', purpose: 'read', channel: 'internal', device_label: 'Laptop B' });
  });

  it('confirms with the project the page shows', async () => {
    const { client, calls } = hub([json(201, { binding: { ...BINDING, status: 'pending' } })]);
    const confirmed = await client.confirm('pr/1', 'p1');
    expect(confirmed.ok && confirmed.value.status).toBe('pending');
    expect(calls[0]?.path).toBe('/api/v1/pairings/pr%2F1/confirm');
    expect(sent(calls[0])).toEqual({ project_id: 'p1' });
  });

  it('lists, revokes and reads channels', async () => {
    const { client, calls } = hub([
      json(200, { bindings: [BINDING] }),
      json(200, { binding: { ...BINDING, status: 'revoked', revoked_at: '2026-12-19T11:00:00Z' } }),
      json(200, { channels: ['claude_cloud'], available: ['claude_cloud', 'chatgpt'] }),
      json(200, { channels: [], available: ['claude_cloud', 'chatgpt'] }),
    ]);
    const listed = await client.bindings();
    expect(listed.ok && listed.value.map((b) => [b.id, b.status, b.revoked_at])).toEqual([['b1', 'active', null]]);
    const revoked = await client.revoke('b1');
    expect(revoked.ok && revoked.value.status).toBe('revoked');
    expect(calls[1]?.path).toBe('/api/v1/bindings/b1/revoke');
    const channels = await client.channels('p1');
    expect(channels).toEqual({ ok: true, value: { channels: ['claude_cloud'], available: ['claude_cloud', 'chatgpt'] } });
    await client.setChannels('p1', []);
    expect(calls[3]?.init?.method).toBe('PUT');
    expect(sent(calls[3])).toEqual({ channels: [] });
  });

  it('reads the AI clients of a project and allows one of them', async () => {
    const { client, calls } = hub([
      json(200, CLIENTS),
      json(201, { binding: { ...BINDING, kind: 'client', channel: 'chatgpt' } }),
      json(409, { error: { code: 'identity_not_linked', message: 'x' } }),
    ]);
    const read = await client.aiClients('p1');
    expect(read.ok && read.value.clients.map((c) => [c.label, c.channel_open, c.permission?.id ?? null])).toEqual([
      ['ChatGPT', true, 'b1'],
      ['Claude', false, null],
    ]);
    expect(calls[0]?.path).toBe('/api/v1/projects/p1/mcp-clients');
    const allowed = await client.allowClient('p1', 'c-1');
    expect(allowed.ok && allowed.value.kind).toBe('client');
    expect(calls[1]?.init?.method).toBe('POST');
    expect(header(calls[1], 'X-CSRF-Token')).toBe(CSRF);
    expect(sent(calls[1])).toEqual({ client: 'c-1' });
    expect(await client.allowClient('p1', 'c-1')).toMatchObject({ ok: false, code: 'identity_not_linked' });
  });

  it('reports the Hub error code, a network failure and an unreadable reply', async () => {
    const { client } = hub([
      json(429, { error: { code: 'rate_limited', message: 'x' } }),
      new Error('down'),
      json(201, { pairing: { ...ISSUED, code: 'not-a-code' } }),
    ]);
    expect(await client.issue('p1', 'read', 'internal', 'B')).toMatchObject({ ok: false, status: 429, code: 'rate_limited' });
    expect(await client.issue('p1', 'read', 'internal', 'B')).toMatchObject({ ok: false, status: 0, code: 'network' });
    expect(await client.issue('p1', 'read', 'internal', 'B')).toMatchObject({ ok: false, code: 'bad_reply' });
  });
});

describe('parsers', () => {
  it('refuse replies with missing or wrong fields', () => {
    expect(parseIssued({ ...ISSUED, hub_url: 3 })).toBeNull();
    expect(parsePairing({ ...ISSUED, state: 'weird' })).toBeNull();
    expect(parsePairing({ ...ISSUED, device_name: 7 })).toBeNull();
    expect(parseBinding({ ...BINDING, status: 'unknown' })).toBeNull();
    expect(parseBinding({ ...BINDING, last_used_at: 5 })).toBeNull();
    expect(parseBinding({ ...BINDING, kind: undefined })).toBeNull();
    // A device that sends must never be shown as one that reads.
    for (const purpose of [undefined, 'write']) {
      expect(parseIssued({ ...ISSUED, purpose })).toBeNull();
      expect(parsePairing({ ...ISSUED, purpose })).toBeNull();
      expect(parseBinding({ ...BINDING, purpose })).toBeNull();
    }
    expect(parseAiClients({ ...CLIENTS, identity_linked: 'yes' })).toBeNull();
    expect(parseAiClients({ ...CLIENTS, clients: [{ ...CLIENTS.clients[0], permission: { id: 'b1' } }] })).toBeNull();
    expect(parseAiClients({ enabled: false, identity_linked: false, clients: [] })).toEqual({
      enabled: false,
      mcp_url: null,
      identity_linked: false,
      clients: [],
    });
  });

  it('read optional fields that are absent as null', () => {
    const pairing = parsePairing({ ...ISSUED, state: 'claimed', device_name: 'B-PC', claim_peer: '10.0.0.7' });
    expect(pairing).toMatchObject({ state: 'claimed', device_name: 'B-PC', claim_peer: '10.0.0.7', binding_id: null });
    const binding = parseBinding({ ...BINDING, project_name: undefined, device_name: undefined });
    expect(binding).toMatchObject({ project_name: null, device_name: null, revoked_at: null });
  });
});
