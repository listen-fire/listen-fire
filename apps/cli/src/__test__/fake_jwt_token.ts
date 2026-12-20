// What a jwtBearer test through the real tool needs besides the tool: a token address on
// loopback that checks each statement with the public half of a key made for tests and answers a
// token, a vendor on loopback that records the bearer it is shown, and the key's own text, so a
// test can search anything the tool printed or a module received for a part of it. Nothing here
// reaches outside the machine.

import assert from 'node:assert/strict';
import { createPublicKey, verify } from 'node:crypto';
import { createServer, type Server, type ServerResponse } from 'node:http';
import { readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

export const KEYS = resolve(__dirname, '../../../../crates/lf/testdata/jwt_bearer');
export const SCOPE = 'https://www.googleapis.com/auth/cloud-platform';
export const EMAIL = 'wake@project.iam.gserviceaccount.example';

/** A test key file's PEM, its comment lines (which say it guards nothing) left out. */
export function pem(name: string): string {
  return readFileSync(join(KEYS, name), 'utf8')
    .split('\n')
    .filter((line) => !line.startsWith('#'))
    .join('\n');
}

/** Three whole lines of the test key's body, each distinctive: none of them may appear in anything but the secrets file. */
export function keyParts(): string[] {
  const body = pem('pkcs8_2048.pem')
    .split('\n')
    .filter((line) => line.length > 0 && !line.startsWith('-----'));
  assert.ok(body.length >= 12, 'the test key has a body of many lines');
  return [body[2] ?? '', body[7] ?? '', body[body.length - 3] ?? ''];
}

/** Fails if any part of the test key is in any of `texts`, each named by its label. */
export function assertNoKey(texts: Record<string, string>): void {
  for (const [label, text] of Object.entries(texts)) {
    for (const part of keyParts()) assert.ok(!text.includes(part), `${label} holds a part of the private key`);
    assert.ok(!text.includes('BEGIN PRIVATE KEY'), `${label} holds the key's first line`);
  }
}

/** The google_service_account declaration, as a module declares it; `scope` is the one thing a test varies. */
export function googleCredential(scope = SCOPE): Record<string, unknown> {
  return {
    name: 'gsa',
    kind: 'jwtBearer',
    fields: [{ name: 'client_email', secret: false }, { name: 'private_key' }, { name: 'subject', secret: false, optional: true }],
    jwtBearer: {
      key: 'private_key',
      algorithm: 'RS256',
      claims: { iss: { field: 'client_email' }, scope: { text: scope }, sub: { field: 'subject', optional: true } },
      audience: 'tokenAddress',
      statementSeconds: 300,
      tokenAddress: [{ text: 'https://oauth2.googleapis.com/token' }],
      statementIn: 'assertionForm',
      answer: { token: 'access_token', expiresIn: 'expires_in' },
    },
  };
}

export interface Exchange {
  path: string;
  claims: Record<string, unknown>;
  /** What the token address was sent, whole. */
  body: string;
  verified: boolean;
}

export interface FakeTokenAddress {
  url: string;
  exchanges: Exchange[];
  /** While set, every statement is refused as a vendor refuses a key it has revoked, with this reason; unset, statements are answered again. */
  revoked: string | undefined;
  /** From now, no statement is answered until `release`: `asked` settles when the first one arrives. */
  holdAnswers(): { asked: Promise<void>; release(): void };
  close(): Promise<void>;
}

/** A token address on loopback: it checks each statement with the test key's public half and answers
 *  `ya29.minted-<n>`, living `lifetimeSeconds`. */
export async function fakeTokenAddress(options: { lifetimeSeconds?: number } = {}): Promise<FakeTokenAddress> {
  const publicKey = createPublicKey(pem('pkcs8_2048.pub.pem'));
  const exchanges: Exchange[] = [];
  let held: Promise<void> = Promise.resolve();
  let arrived: () => void = () => {};
  const server = createServer((req, res) => {
    let body = '';
    req.on('data', (chunk) => (body += chunk));
    req.on('end', () => {
      arrived();
      void held.then(() => answer(body, req.url ?? '', res));
    });
  });
  const answer = (body: string, path: string, res: ServerResponse): void => {
    const assertion = new URLSearchParams(body).get('assertion') ?? '';
    const [header = '', payload = '', signature = ''] = assertion.split('.');
    const verified = verify('RSA-SHA256', Buffer.from(`${header}.${payload}`), publicKey, Buffer.from(signature, 'base64url'));
    exchanges.push({ path, claims: JSON.parse(Buffer.from(payload, 'base64url').toString('utf8') || '{}') as Record<string, unknown>, body, verified });
    if (made.revoked !== undefined) {
      res.writeHead(400, { 'content-type': 'application/json' });
      res.end(JSON.stringify({ error: 'invalid_grant', error_description: made.revoked }));
      return;
    }
    res.writeHead(verified ? 200 : 401, { 'content-type': 'application/json' });
    res.end(JSON.stringify(verified ? { access_token: `ya29.minted-${exchanges.length}`, expires_in: options.lifetimeSeconds ?? 3599 } : { error: 'invalid_grant' }));
  };
  const holdAnswers = (): { asked: Promise<void>; release(): void } => {
    let release = (): void => {};
    held = new Promise<void>((done) => (release = done));
    const asked = new Promise<void>((done) => (arrived = done));
    return { asked, release };
  };
  const made: FakeTokenAddress = { url: `http://127.0.0.1:${await listening(server)}/token`, exchanges, revoked: undefined, holdAnswers, close: () => closing(server) };
  return made;
}

export interface FakeVendor {
  port: number;
  /** The authorization header of each request it took. */
  bearers: string[];
  /** Every request it took, head and body, as text. */
  raw: string[];
  close(): Promise<void>;
}

/** A vendor on loopback that answers `ok` to a request showing a bearer, and records what it was shown. */
export async function fakeVendor(): Promise<FakeVendor> {
  const bearers: string[] = [];
  const raw: string[] = [];
  const server = createServer((req, res) => {
    let body = '';
    req.on('data', (chunk) => (body += chunk));
    req.on('end', () => {
      const bearer = String(req.headers.authorization ?? '');
      bearers.push(bearer);
      raw.push(`${req.method} ${req.url}\n${JSON.stringify(req.headers)}\n${body}`);
      res.writeHead(bearer.startsWith('Bearer ya29.') ? 200 : 401, { 'content-type': 'text/plain', connection: 'close' });
      res.end(bearer.startsWith('Bearer ya29.') ? 'vendor-ok' : 'vendor-refused');
    });
  });
  const port = await listening(server);
  return { port, bearers, raw, close: () => closing(server) };
}

async function listening(server: Server): Promise<number> {
  await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
  const address = server.address();
  assert.ok(address !== null && typeof address === 'object');
  return address.port;
}

async function closing(server: Server): Promise<void> {
  server.closeAllConnections();
  await new Promise<void>((done) => server.close(() => done()));
}
