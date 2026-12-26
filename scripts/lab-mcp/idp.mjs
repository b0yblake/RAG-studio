// Lab only: the maintained `oidc-provider` library as the organisation's
// identity provider for scripts/smoke-http-mcp.ps1, over HTTPS on loopback
// with a certificate of the lab CA. Everything is in memory; the sign-in
// page is the library's own development page, which accepts any login.
//
//   node idp.mjs <port> <cert.pem> <key.pem> <redirect-uri> <client-id>...
//
// Prints one line `ready <issuer>`, then serves until it is stopped.
import { generateKeyPairSync, randomBytes } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { createServer } from 'node:https';
import { Provider } from 'oidc-provider';

const [port, cert, key, redirect, ...clients] = process.argv.slice(2);
if (!clients.length) {
  console.error('usage: node idp.mjs <port> <cert.pem> <key.pem> <redirect-uri> <client-id>...');
  process.exit(2);
}

const signing = generateKeyPairSync('rsa', { modulusLength: 2048 }).privateKey.export({ format: 'jwk' });
const issuer = `https://127.0.0.1:${port}`;
const provider = new Provider(issuer, {
  clients: clients.map((client_id) => ({
    client_id,
    redirect_uris: [redirect],
    response_types: ['code'],
    grant_types: ['authorization_code', 'refresh_token'],
    token_endpoint_auth_method: 'none',
  })),
  cookies: { keys: [randomBytes(32).toString('hex')] },
  jwks: { keys: [{ ...signing, use: 'sig', alg: 'RS256', kid: 'lab-1' }] },
  findAccount: (_ctx, id) => ({ accountId: id, claims: () => ({ sub: id }) }),
  features: {
    devInteractions: { enabled: true },
    revocation: { enabled: true, allowedPolicy: () => true },
    // One audience per project (RFC 8707): the address of its MCP endpoint.
    resourceIndicators: {
      enabled: true,
      useGrantedResource: () => true,
      getResourceServerInfo: (_ctx, resource) => ({
        scope: 'rag:read',
        audience: resource,
        accessTokenFormat: 'jwt',
        accessTokenTTL: 300,
        jwt: { sign: { alg: 'RS256' } },
      }),
    },
  },
  // Renewing is allowed without `offline_access`: what a chat client needs.
  issueRefreshToken: (_ctx, client) => client.grantTypeAllowed('refresh_token'),
});
provider.on('server_error', (_ctx, error) => console.error('server_error', error.message));

createServer({ cert: readFileSync(cert), key: readFileSync(key) }, provider.callback())
  .listen(Number(port), '127.0.0.1', () => console.log(`ready ${issuer}`));
