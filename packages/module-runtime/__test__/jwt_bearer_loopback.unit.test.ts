// The token call of a Node host against real servers on this machine: what a fake fetch cannot show, because
// a fake ignores `redirect` and hands back whatever body it is given.

import { readFileSync } from 'node:fs';
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http';
import type { AddressInfo } from 'node:net';
import { join } from 'node:path';

import { WireCredentialDeclaration } from 'engine-contracts';

import { createSecretsFamily } from '../secrets/family';
import { DEFAULT_TOKEN_SETTINGS, jwtBearerRefresher, pinFields, tokenPinOf, withTokenAddressOverride, type JwtBearerCredential } from '../secrets/jwt_bearer';
import { createMemoryVault } from '../secrets/memory';

const TESTDATA = join(__dirname, '../../../crates/lf/testdata/jwt_bearer');
const read = (name: string) => readFileSync(join(TESTDATA, name), 'utf8');
const KEY = read('pkcs8_2048.pem');
const MODULE = '@acme/wake';

const parsed = WireCredentialDeclaration.parse(JSON.parse(read('declarations.json')).refusedBase);
if (parsed.kind !== 'jwtBearer') throw new Error('the shared base is a jwtBearer declaration');
const GOOGLE: JwtBearerCredential = parsed;

interface Listener {
  server: Server;
  port: number;
  requests: string[];
}

const started: Server[] = [];

async function listening(answer: (request: IncomingMessage, response: ServerResponse) => void): Promise<Listener> {
  const requests: string[] = [];
  const server = createServer((request, response) => {
    requests.push(`${request.method} ${request.url}`);
    request.resume();
    request.on('end', () => answer(request, response));
  });
  await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
  started.push(server);
  return { server, port: (server.address() as AddressInfo).port, requests };
}

afterEach(async () => {
  for (const server of started.splice(0)) {
    server.closeAllConnections();
    await new Promise<void>((done) => server.close(() => done()));
  }
});

/** A refresh of a credential whose token address is `address`, through the real `fetch`. The pin is made as an
 *  embedder that allowed the address would make it, so what is tried is the refresher's own rule. */
async function refreshedAt(address: string, options: { allowTokenAddressOverride: boolean } = { allowTokenAddressOverride: true }): Promise<{ ok: true } | { ok: false; why: string }> {
  const declaration = withTokenAddressOverride(MODULE, GOOGLE, address, { allowOverride: true });
  const fields = { client_email: 'robot@example.test', private_key: KEY, oauth_token_url: address, ...pinFields(tokenPinOf(declaration, MODULE)) };
  const family = createSecretsFamily({ backend: createMemoryVault({ gsa: fields }) });
  const refresher = jwtBearerRefresher({ module: MODULE, declaration: GOOGLE, settings: { ...DEFAULT_TOKEN_SETTINGS, ...options } });
  return family.refresh('gsa', { seenVersion: (await family.resolve('gsa')).version, refresher }).then(
    () => ({ ok: true as const }),
    (error: unknown) => ({ ok: false as const, why: error instanceof Error ? error.message : String(error) }),
  );
}

describe('the token call against a real server', () => {
  test.each([307, 308])('a %i answer is not followed: the second server is sent nothing, and the exchange fails by name', async (status) => {
    const second = await listening((_request, response) => {
      response.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({ access_token: 'ya29.stolen', expires_in: 3599 }));
    });
    const first = await listening((_request, response) => {
      response.writeHead(status, { location: `http://127.0.0.1:${second.port}/token` }).end();
    });
    const outcome = await refreshedAt(`http://127.0.0.1:${first.port}/token`);
    expect(first.requests).toEqual(['POST /token']);
    expect(second.requests).toEqual([]);
    expect(outcome.ok).toBe(false);
    if (!outcome.ok) expect(outcome.why).toContain(`HTTP ${status} from http://127.0.0.1:${first.port}:`);
  });

  test('an answer over 1 MiB fails by name, and the read stops long before the server is done', async () => {
    const total = 64 * 1024 * 1024;
    const chunk = Buffer.alloc(64 * 1024, 0x61);
    let written = 0;
    let hungUp = false;
    const big = await listening((_request, response) => {
      response.writeHead(200, { 'content-type': 'application/json' });
      response.on('close', () => {
        hungUp = true;
      });
      const more = (): void => {
        while (written < total && !response.destroyed) {
          written += chunk.length;
          if (!response.write(chunk)) {
            response.once('drain', more);
            return;
          }
        }
        if (!response.destroyed) response.end();
      };
      more();
    });
    const outcome = await refreshedAt(`http://127.0.0.1:${big.port}/token`);
    expect(outcome).toEqual({ ok: false, why: expect.stringContaining(`http://127.0.0.1:${big.port}/token: the answer was longer than 1 MiB`) });
    await new Promise((done) => setTimeout(done, 100));
    expect(hungUp).toBe(true);
    expect(written).toBeLessThan(total / 2);
  });

  test('an answer over 1 MiB names the address by its scheme, host and path, never its query', async () => {
    const big = await listening((_request, response) => {
      response.writeHead(200, { 'content-type': 'application/json' }).end(Buffer.alloc(2 * 1024 * 1024, 0x61));
    });
    const outcome = await refreshedAt(`http://127.0.0.1:${big.port}/token?api_key=hunter2#frag`);
    expect(outcome).toEqual({ ok: false, why: expect.stringContaining(`http://127.0.0.1:${big.port}/token: the answer was longer than 1 MiB`) });
    if (!outcome.ok) expect(outcome.why).not.toMatch(/hunter2|api_key|frag/);
  });

  test('an override is refused by name unless the embedding program switched overrides on, and then no request is made', async () => {
    const local = await listening((_request, response) => {
      response.writeHead(500, { 'content-type': 'text/plain' }).end('internal reply the tenant must not read');
    });
    const refused = await refreshedAt(`http://127.0.0.1:${local.port}/token`, { allowTokenAddressOverride: false });
    expect(local.requests).toEqual([]);
    expect(refused).toEqual({ ok: false, why: expect.stringContaining("the credential's oauth_token_url is not accepted on this host") });
    if (!refused.ok) expect(refused.why).not.toContain('internal reply');
    const allowed = await refreshedAt(`http://127.0.0.1:${local.port}/token`, { allowTokenAddressOverride: true });
    expect(local.requests).toEqual(['POST /token']);
    expect(allowed).toEqual({ ok: false, why: expect.stringContaining('HTTP 500') });
  });

  const OVERRIDES = [
    'https://example.test/token',
    'https://localhost./token',
    'https://x.localhost/token',
    'https://0.0.0.0/token',
    'https://[::]/token',
    'https://[::ffff:7f00:1]/token',
    'https://10.0.0.1/token',
    'https://169.254.169.254/token',
    'http://example.test/token',
  ];

  test.each(OVERRIDES)('with overrides off, %s is refused by name before anything is signed or requested', async (address) => {
    let calls = 0;
    const fetch: typeof globalThis.fetch = () => {
      calls += 1;
      throw new Error('a request was made');
    };
    const declaration = { ...GOOGLE, jwtBearer: { ...GOOGLE.jwtBearer, tokenAddress: [{ text: address }] } };
    const fields = { client_email: 'robot@example.test', private_key: KEY, oauth_token_url: address, ...pinFields(tokenPinOf(declaration, MODULE)) };
    const family = createSecretsFamily({ backend: createMemoryVault({ gsa: fields }) });
    const refresher = jwtBearerRefresher({ module: MODULE, declaration: GOOGLE, fetch, settings: DEFAULT_TOKEN_SETTINGS });
    const outcome = await family.refresh('gsa', { seenVersion: (await family.resolve('gsa')).version, refresher }).then(
      () => 'no refusal',
      (error: unknown) => (error instanceof Error ? error.message : String(error)),
    );
    expect(calls).toBe(0);
    expect(outcome).toContain(`module "${MODULE}": the credential's oauth_token_url is not accepted on this host`);
    expect(outcome).toContain('allowTokenAddressOverride');
  });

  test.each(OVERRIDES)('with overrides off, %s is not accepted by withTokenAddressOverride', (address) => {
    expect(() => withTokenAddressOverride(MODULE, GOOGLE, address)).toThrow(`module "${MODULE}": the credential's oauth_token_url is not accepted on this host`);
  });

  test('with overrides off, an override equal to the declared address is the declared address, and the call is made to it', async () => {
    const declared = GOOGLE.jwtBearer.tokenAddress[0];
    if (declared === undefined || !('text' in declared)) throw new Error('the base declares fixed text');
    expect(withTokenAddressOverride(MODULE, GOOGLE, declared.text)).toBe(GOOGLE);
    const requested: string[] = [];
    const fetch: typeof globalThis.fetch = async (input) => {
      requested.push(String(input));
      return new Response(JSON.stringify({ access_token: 'ya29.fine', expires_in: 3599 }), { status: 200, headers: { 'content-type': 'application/json' } });
    };
    const fields = { client_email: 'robot@example.test', private_key: KEY, oauth_token_url: declared.text, ...pinFields(tokenPinOf(GOOGLE, MODULE)) };
    const family = createSecretsFamily({ backend: createMemoryVault({ gsa: fields }) });
    const refresher = jwtBearerRefresher({ module: MODULE, declaration: GOOGLE, fetch, settings: DEFAULT_TOKEN_SETTINGS });
    await family.refresh('gsa', { seenVersion: (await family.resolve('gsa')).version, refresher });
    expect(requested).toEqual([declared.text]);
  });

  test('with overrides on, the override is the address, under the rule the operator typed one is held to', () => {
    const on = { allowOverride: true };
    expect(withTokenAddressOverride(MODULE, GOOGLE, 'https://idp.example.test/token', on).jwtBearer.tokenAddress).toEqual([{ text: 'https://idp.example.test/token' }]);
    expect(withTokenAddressOverride(MODULE, GOOGLE, 'http://127.0.0.1:9/token', on).jwtBearer.tokenAddress).toEqual([{ text: 'http://127.0.0.1:9/token' }]);
    expect(() => withTokenAddressOverride(MODULE, GOOGLE, 'http://example.test/token', on)).toThrow('must be https, or http to this machine');
  });
});
