// Lab only: one AI-client session for scripts/smoke-http-mcp.ps1, with the
// official MCP client SDK (not the library the Hub is built with). Reads one
// JSON command per line on stdin and answers one JSON line each on stdout.
// It is a test client, not an AI: it calls exactly what it is told.
//
//   {"op":"connect","url":...,"client_id":...,"redirect":...,"login":...}
//       MCP over HTTPS: discovers the provider from the Hub's challenge,
//       signs `login` in on the provider's page, PKCE, then the handshake.
//   {"op":"stdio","command":...,"args":[...],"env":{...}}   the bridge
//   {"op":"tools"} · {"op":"call","tool":...,"args":{...}}
//   {"op":"refresh"} · {"op":"signout"} · {"op":"token"} · {"op":"close"}
//
// Trust the lab CA with NODE_EXTRA_CA_CERTS.
import { createInterface } from 'node:readline';
import { auth, discoverAuthorizationServerMetadata, refreshAuthorization } from '@modelcontextprotocol/sdk/client/auth.js';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';

/// The person's browser on the provider's pages: keeps cookies, follows
/// redirects, fills the sign-in form and agrees, until the provider sends
/// it back to the client.
async function browse(start, redirect, login) {
  const cookies = new Map();
  let url = new URL(start);
  let init = {};
  for (let step = 0; step < 12; step += 1) {
    const reply = await fetch(url, {
      ...init,
      redirect: 'manual',
      headers: { ...init.headers, cookie: [...cookies].map(([k, v]) => `${k}=${v}`).join('; ') },
    });
    for (const line of reply.headers.getSetCookie()) {
      const [pair] = line.split(';');
      const at = pair.indexOf('=');
      cookies.set(pair.slice(0, at), pair.slice(at + 1));
    }
    const to = reply.headers.get('location');
    if (to) {
      url = new URL(to, url);
      if (url.href.startsWith(redirect)) return url;
      init = {};
      continue;
    }
    const page = await reply.text();
    const action = /<form[^>]*action="([^"]+)"/.exec(page)?.[1];
    const prompt = /name="prompt" value="(\w+)"/.exec(page)?.[1];
    if (!action || !prompt) throw new Error(`the provider answered HTTP ${reply.status} without a form`);
    url = new URL(action, url);
    const form = new URLSearchParams(prompt === 'login' ? { prompt, login, password: 'x' } : { prompt });
    init = { method: 'POST', body: form, headers: { 'content-type': 'application/x-www-form-urlencoded' } };
  }
  throw new Error('the provider never sent the browser back');
}

class LabAuth {
  constructor({ client_id, redirect, login }) {
    Object.assign(this, { client_id, redirect, login });
  }
  get redirectUrl() { return this.redirect; }
  get clientMetadata() {
    return {
      client_name: 'lab', redirect_uris: [this.redirect], response_types: ['code'],
      grant_types: ['authorization_code', 'refresh_token'], token_endpoint_auth_method: 'none',
    };
  }
  clientInformation() { return { client_id: this.client_id }; }
  tokens() { return this.saved; }
  saveTokens(tokens) { this.saved = tokens; }
  state() { return crypto.randomUUID(); }
  saveCodeVerifier(verifier) { this.verifier = verifier; }
  codeVerifier() { return this.verifier; }
  async redirectToAuthorization(url) {
    const back = await browse(url, this.redirect, this.login);
    const code = back.searchParams.get('code');
    if (!code) throw new Error(back.searchParams.get('error') ?? 'no code');
    if (back.searchParams.get('state') !== url.searchParams.get('state')) throw new Error('state changed');
    this.code = code;
  }
}

let client;
let person;
let server;

async function open(transport) {
  await client?.close();
  client = new Client({ name: 'rag-lab-client', version: '0.0.0' });
  await client.connect(transport);
  return { server: client.getServerVersion(), protocol: transport.protocolVersion ?? null };
}

async function provider() {
  return discoverAuthorizationServerMetadata(new URL(person.issuer));
}

const ops = {
  async connect(command) {
    const url = new URL(command.url);
    const bare = await fetch(url, {
      method: 'POST',
      headers: { 'content-type': 'application/json', accept: 'application/json, text/event-stream' },
      body: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/list' }),
    });
    const challenge = bare.headers.get('www-authenticate') ?? '';
    const from = /resource_metadata="([^"]+)"/.exec(challenge)?.[1];
    if (bare.status !== 401 || !from) throw new Error(`not challenged: HTTP ${bare.status}`);
    const described = await (await fetch(from)).json();
    person = new LabAuth(command);
    [person.issuer] = described.authorization_servers;
    const options = { serverUrl: url, resourceMetadataUrl: new URL(from), scope: 'rag:read' };
    await auth(person, options);
    await auth(person, { ...options, authorizationCode: person.code });
    server = url;
    return open(new StreamableHTTPClientTransport(url, { authProvider: person }));
  },
  async stdio({ command, args, env }) {
    return open(new StdioClientTransport({ command, args, env: { ...process.env, ...env }, stderr: 'ignore' }));
  },
  async tools() {
    const { tools } = await client.listTools();
    return { tools };
  },
  async call({ tool, args }) {
    const result = await client.callTool({ name: tool, arguments: args });
    return { error: result.isError === true, blocks: result.content.length, text: result.content[0].text };
  },
  async refresh() {
    const before = person.saved;
    const metadata = await provider();
    person.saved = {
      refresh_token: before.refresh_token,
      ...(await refreshAuthorization(person.issuer, {
        metadata, clientInformation: person.clientInformation(), refreshToken: before.refresh_token, resource: server,
      })),
    };
    return { renewed: person.saved.access_token !== before.access_token };
  },
  /// What a client does when its person signs out: the provider withdraws
  /// the refresh token and everything granted with it.
  async signout() {
    const metadata = await provider();
    const reply = await fetch(metadata.revocation_endpoint, {
      method: 'POST',
      body: new URLSearchParams({
        token: person.saved.refresh_token, token_type_hint: 'refresh_token', client_id: person.client_id,
      }),
    });
    return { status: reply.status };
  },
  /// The tokens, for the smoke's own search for leaks. Lab values only.
  async token() { return { access: person.saved.access_token, refresh: person.saved.refresh_token }; },
  async close() { await client?.close(); client = undefined; return {}; },
};

for await (const line of createInterface({ input: process.stdin })) {
  if (!line.trim()) continue;
  let reply;
  try {
    const command = JSON.parse(line);
    reply = { ok: true, ...(await ops[command.op](command)) };
  } catch (error) {
    reply = { ok: false, failure: String(error?.message ?? error).slice(0, 400), code: error?.code ?? null };
  }
  process.stdout.write(`${JSON.stringify(reply)}\n`);
}
await client?.close();
