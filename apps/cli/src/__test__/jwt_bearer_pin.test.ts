// A jwtBearer credential's declaration printed and pinned, through the real
// `listen-fire`: `connect` and `credential add` print how the token is made,
// `credential add` stores the pin, a run makes a token at a fake token address
// on loopback, and a declaration changed after that refuses the next exchange
// by name until `connect` approves it again. An entry from the environment is
// pinned with what `connect --print-pin` prints. The key pair is the one made
// for tests under crates/lf/testdata/jwt_bearer; nothing reaches a vendor.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createPublicKey, verify } from 'node:crypto';
import { createServer, type Server } from 'node:http';
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { parse, stringify } from 'yaml';
import { EXAMPLE } from './example';
import { lf, ok } from './interactive';

const EVENT = 'events/company_created.json';
const KEYS = resolve(__dirname, '../../../../crates/lf/testdata/jwt_bearer');
const SCOPE = 'https://www.googleapis.com/auth/cloud-platform';
const EMAIL = 'wake@project.iam.gserviceaccount.example';

/** A test key file's PEM, its comment lines (which say it guards nothing) left out. */
function pem(name: string): string {
  return readFileSync(join(KEYS, name), 'utf8')
    .split('\n')
    .filter((line) => !line.startsWith('#'))
    .join('\n');
}

function google(scope = SCOPE): Record<string, unknown> {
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

const METHODS = "    methods: Object.keys(METHODS).filter((m) => m !== 'manifest' && (m !== 'runPeriodic' || periodicTask !== undefined)),\n";

/** The example, its external declaring `credentials` (rewritten in place by a second call). */
function declare(dir: string, credentials: unknown[]): void {
  const server = join(dir, 'externals/acme_crm/server.mjs');
  const source = readFileSync(join(EXAMPLE, 'externals/acme_crm/server.mjs'), 'utf8');
  assert.ok(source.includes(METHODS), 'the example external changed; update this test patch');
  writeFileSync(server, source.replace(METHODS, `${METHODS}    credentials: ${JSON.stringify(credentials)},\n`));
}

function project(): string {
  const dir = mkdtempSync(join(tmpdir(), 'lf-jwt-pin-'));
  cpSync(EXAMPLE, dir, { recursive: true, filter: (src) => !src.includes(`${EXAMPLE}/.lf`) });
  mkdirSync(join(dir, '.lf'), { recursive: true });
  declare(dir, [google()]);
  return dir;
}

type Entries = Record<string, Record<string, string>>;

function secretsFile(dir: string): Entries {
  const parsed = (parse(readFileSync(join(dir, '.lf/secrets.yaml'), 'utf8')) ?? {}) as Record<string, Record<string, unknown>>;
  return Object.fromEntries(Object.entries(parsed).map(([name, entry]) => [name, Object.fromEntries(Object.entries(entry).map(([k, v]) => [k, String(v)]))]));
}

interface Exchange {
  path: string;
  claims: Record<string, unknown>;
  verified: boolean;
}

/** A token address on loopback: it checks each statement with the test key's public half and answers a token. */
async function fakeTokenAddress(): Promise<{ url: string; exchanges: Exchange[]; server: Server }> {
  const publicKey = createPublicKey(pem('pkcs8_2048.pub.pem'));
  const exchanges: Exchange[] = [];
  const server = createServer((req, res) => {
    let body = '';
    req.on('data', (chunk) => (body += chunk));
    req.on('end', () => {
      const assertion = new URLSearchParams(body).get('assertion') ?? '';
      const [header = '', payload = '', signature = ''] = assertion.split('.');
      const verified = verify('RSA-SHA256', Buffer.from(`${header}.${payload}`), publicKey, Buffer.from(signature, 'base64url'));
      exchanges.push({ path: req.url ?? '', claims: JSON.parse(Buffer.from(payload, 'base64url').toString('utf8') || '{}') as Record<string, unknown>, verified });
      res.writeHead(verified ? 200 : 401, { 'content-type': 'application/json' });
      res.end(JSON.stringify(verified ? { access_token: `ya29.minted-${exchanges.length}`, expires_in: 3599 } : { error: 'invalid_grant' }));
    });
  });
  await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
  const address = server.address();
  assert.ok(address !== null && typeof address === 'object');
  return { url: `http://127.0.0.1:${address.port}/token`, exchanges, server };
}

function connect(dir: string, tokenUrl: string, options: { env?: Record<string, string>; args?: string[] } = {}) {
  return lf(dir, ['connect', 'acme_crm', '--yes', '--server-secret', 'dev-acme-token', '--oauth-token-url', tokenUrl, ...(options.args ?? [])], { env: options.env ?? {} });
}

/** The digest `connect --print-pin` prints for the declaration the module holds now. */
async function printedDigest(dir: string): Promise<string> {
  const printed = await ok(lf(dir, ['connect', 'acme_crm', '--print-pin']));
  const digest = /^LF_SECRET__[A-Z_<>]+__LF_TOKEN_DECLARATION=([0-9a-f]{64})$/m.exec(printed)?.[1];
  assert.ok(digest !== undefined, printed);
  return digest;
}

/** Each line of a PEM's body, as a check that none of it was printed. */
function bodyLines(text: string): string[] {
  return text.split('\n').filter((line) => line.length > 0 && !line.startsWith('-----'));
}

test('connect and credential add print the declaration before the key, the pin is stored, a run makes a token, and a changed declaration refuses the next exchange until approved', async () => {
  const fake = await fakeTokenAddress();
  const dir = project();
  try {
    const connected = await ok(connect(dir, fake.url));
    assert.match(connected, /^ {2}the token address: "http:\/\/127\.0\.0\.1:\d+\/token"$/m, connected);
    assert.match(connected, /^ {2}the token host: "127\.0\.0\.1"$/m);
    assert.match(connected, /^ {4}"scope": "https:\/\/www\.googleapis\.com\/auth\/cloud-platform"$/m);
    assert.match(connected, /^ {2}listen-fire does not hold acme_crm to a list of hosts, so this printout is the only check on where the statement goes$/m);
    // The address, its host and the sentence about no list of hosts come before every claim; the printout ends repeating the host and counting its lines.
    const printout = connected.split('\n');
    const first = printout.findIndex((line) => line.startsWith("acme_crm's credential "));
    assert.match(printout[first + 1] ?? '', /^ {2}the token address: "http:\/\/127\.0\.0\.1:\d+\/token"$/, connected);
    assert.match(printout[first + 2] ?? '', /^ {2}the token host: "127\.0\.0\.1"$/);
    assert.equal(printout[first + 3], '  listen-fire does not hold acme_crm to a list of hosts, so this printout is the only check on where the statement goes');
    const closing = printout.findIndex((line) => line.startsWith('  the statement goes to the token host '));
    assert.equal(printout[closing], `  the statement goes to the token host "127.0.0.1"; this declaration printed ${closing - first + 1} lines, this one included`);
    assert.ok(printout.findIndex((line) => line.includes('"scope"')) > first + 3, 'the claims follow the address');

    // Google's key file as it is downloaded, pretty printed over many lines, pasted into the key field, which is asked first.
    const keyFile = JSON.stringify({ type: 'service_account', project_id: 'p', private_key_id: 'abc', private_key: pem('pkcs8_2048.pem'), client_email: EMAIL, client_id: '123' }, null, 2);
    const added = await ok(lf(dir, ['credential', 'add', '--module', 'acme_crm', 'acme'], { answers: [keyFile, ''] }));
    const printed = added.indexOf('  every field but "private_key" is sent to acme_crm');
    const asked = added.indexOf("private_key (the key: paste its PEM, or a Google service account's whole JSON key file, of which only the private_key and client_email are kept): ");
    assert.match(added, /^ {2}8 lines read$/m);
    assert.match(added, /^ {2}read as Google's key file: kept private_key and client_email; the rest of the file is not kept$/m);
    assert.ok(printed >= 0 && asked > printed, `the declaration is printed before the key is asked:\n${added}`);
    assert.ok(added.indexOf('    "scope": "https://www.googleapis.com/auth/cloud-platform"') < asked);
    assert.ok(!added.includes('client_email: '), `the email is read from the key file, not asked:\n${added}`);
    assert.match(added, /^ {4}"iss": "wake@project\.iam\.gserviceaccount\.example"$/m);
    assert.ok(!added.includes('BEGIN PRIVATE KEY'), 'the key is never printed');
    const acme = secretsFile(dir).acme;
    assert.ok(acme !== undefined);
    assert.match(acme.private_key ?? '', /^-----BEGIN PRIVATE KEY-----\n/);
    assert.equal(acme.client_email, EMAIL);
    assert.equal(acme.project_id, undefined, 'the rest of the key file is not kept');
    assert.equal(acme.client_id, undefined);
    assert.match(acme.lf_token_declaration ?? '', /^[0-9a-f]{64}$/);
    assert.equal(acme.lf_token_key_field, 'private_key');
    assert.equal(acme.lf_token_kept_fields, '[]');

    const ran = await lf(dir, ['run', '--event', EVENT]).done;
    assert.equal(ran.code, 0, ran.out);
    assert.equal(fake.exchanges.length, 1, 'one exchange for the run');
    const [made] = fake.exchanges;
    assert.ok(made?.verified, 'the statement verifies with the public half');
    assert.equal(made?.path, '/token');
    assert.equal(made?.claims.iss, EMAIL);
    assert.equal(made?.claims.scope, SCOPE);
    assert.equal(made?.claims.aud, fake.url);
    assert.equal(Number(made?.claims.exp) - Number(made?.claims.iat), 300);
    assert.equal(secretsFile(dir).acme?.access_token, 'ya29.minted-1');

    // The module now declares another scope; once the token held has ended, the next exchange is refused.
    declare(dir, [google(`${SCOPE}.read-only`)]);
    const file = join(dir, '.lf/secrets.yaml');
    const entries = parse(readFileSync(file, 'utf8')) as Record<string, Record<string, unknown>>;
    const held = entries.acme;
    assert.ok(held !== undefined);
    // As an hour later: the token has ended, and the last attempt is long past the gap between attempts.
    held.expires_at = '2000-01-01T00:00:00.000Z';
    held.lf_token_attempted_at = '2000-01-01T00:00:00.000Z';
    writeFileSync(file, stringify(entries), { mode: 0o600 });
    const refused = await lf(dir, ['run', '--event', EVENT]).done;
    assert.notEqual(refused.code, 0, refused.out);
    assert.match(
      refused.out,
      /TOKEN_DECLARATION_CHANGED: acme_crm's credential "acme" declares a token address or claims that were not approved at connect: run listen-fire connect acme_crm again, or set LF_SECRET__ACME__LF_TOKEN_DECLARATION to what listen-fire connect acme_crm --print-pin prints/,
    );
    assert.equal(fake.exchanges.length, 1, 'no exchange from a declaration nobody approved');

    // --yes approves only a credential with no pin yet: a changed declaration is refused, and the old pin stays.
    const unread = await connect(dir, fake.url).done;
    assert.notEqual(unread.code, 0, unread.out);
    assert.match(unread.out, /TOKEN_DECLARATION_NOT_APPROVED: acme_crm's credential "acme" was approved for another declaration; the one printed here is a change from it/);
    assert.match(unread.out, /^ {4}"scope": "https:\/\/www\.googleapis\.com\/auth\/cloud-platform\.read-only"$/m);
    assert.match(unread.out, /--approve-declaration <digest>/);
    assert.doesNotMatch(unread.out, /approved for credential "acme"/);
    assert.equal(secretsFile(dir).acme?.lf_token_declaration, acme.lf_token_declaration, 'the old pin stays');
    // So does credential update with piped input, before it asks anything.
    const updated = await lf(dir, ['credential', 'update', 'acme'], { answers: ['', '', ''] }).done;
    assert.notEqual(updated.code, 0, updated.out);
    assert.match(updated.out, /TOKEN_DECLARATION_NOT_APPROVED: acme_crm's credential "acme" was approved for another declaration/);
    assert.equal(secretsFile(dir).acme?.lf_token_declaration, acme.lf_token_declaration);
    // A digest that is not the declaration's is refused by name.
    const wrong = await connect(dir, fake.url, { args: ['--approve-declaration', '0'.repeat(64)] }).done;
    assert.notEqual(wrong.code, 0, wrong.out);
    assert.match(wrong.out, /DECLARATION_DIGEST_DIFFERS: --approve-declaration 0{64} is not the digest of any jwtBearer declaration acme_crm holds now/);
    assert.equal(secretsFile(dir).acme?.lf_token_declaration, acme.lf_token_declaration);

    // With the digest of the declaration printed, connect approves it for the credential without asking for the key.
    const digest = await printedDigest(dir);
    assert.notEqual(digest, acme.lf_token_declaration);
    const approved = await ok(connect(dir, fake.url, { args: ['--approve-declaration', digest] }));
    assert.match(approved, /^ {4}"scope": "https:\/\/www\.googleapis\.com\/auth\/cloud-platform\.read-only"$/m);
    assert.match(approved, /approved for credential "acme": its next token is made from this declaration/);
    assert.ok(!approved.includes('private_key ('), `the key is not asked again:\n${approved}`);
    assert.equal(secretsFile(dir).acme?.lf_token_declaration, digest);
    assert.equal(secretsFile(dir).acme?.private_key, acme.private_key, 'the key is unchanged');
    // Another arrival: the first one's delivery has run, and a run of it again runs nothing.
    const another = readFileSync(join(dir, EVENT), 'utf8').replaceAll('c-1', 'c-2');
    writeFileSync(join(dir, 'events/company_created_2.json'), another);
    const again = await lf(dir, ['run', '--event', 'events/company_created_2.json']).done;
    assert.equal(again.code, 0, again.out);
    assert.equal(fake.exchanges.length, 2, again.out);
    assert.equal(fake.exchanges[1]?.claims.scope, `${SCOPE}.read-only`);
  } finally {
    fake.server.close();
    rmSync(dir, { recursive: true, force: true });
  }
});

test('--print-pin with --oauth-token-url prints the digest of the declaration with that address, and writes nothing', async () => {
  const fake = await fakeTokenAddress();
  const dir = project();
  try {
    await ok(connect(dir, fake.url));
    const held = await printedDigest(dir);
    const other = 'http://127.0.0.1:9/other';
    const printed = await ok(lf(dir, ['connect', 'acme_crm', '--print-pin', '--oauth-token-url', other]));
    assert.match(printed, /^ {2}the token address: "http:\/\/127\.0\.0\.1:9\/other"$/m);
    const digest = /^LF_SECRET__[A-Z_<>]+__LF_TOKEN_DECLARATION=([0-9a-f]{64})$/m.exec(printed)?.[1];
    assert.ok(digest !== undefined && digest !== held, printed);
    assert.equal(await printedDigest(dir), held, 'the address given was not written');
  } finally {
    fake.server.close();
    rmSync(dir, { recursive: true, force: true });
  }
});

test('an entry from the environment makes no token until it holds what connect --print-pin prints', async () => {
  const fake = await fakeTokenAddress();
  const dir = project();
  try {
    await ok(connect(dir, fake.url));
    const entry = {
      LF_SECRET__ACME__EXTERNAL: 'acme_crm',
      LF_SECRET__ACME__TOKEN: 'dev-acme-token',
      LF_SECRET__ACME__CLIENT_EMAIL: EMAIL,
      LF_SECRET__ACME__PRIVATE_KEY: pem('pkcs8_2048.pem').replaceAll('\n', '\\n'),
    };
    // connect cannot write an entry from the environment: it says what to set instead.
    const told = await ok(connect(dir, fake.url, { env: entry }));
    assert.match(told, /^credential "acme" comes from the environment, which listen-fire cannot write; to approve this declaration for it, set:$/m);
    assert.match(told, /^ {2}LF_SECRET__ACME__LF_TOKEN_DECLARATION=[0-9a-f]{64}$/m);
    const unpinned = await lf(dir, ['run', '--event', EVENT], { env: entry }).done;
    assert.notEqual(unpinned.code, 0, unpinned.out);
    assert.match(unpinned.out, /TOKEN_DECLARATION_CHANGED: acme_crm's credential "acme"/);
    assert.equal(fake.exchanges.length, 0);

    const printed = await ok(lf(dir, ['connect', 'acme_crm', '--print-pin'], { env: entry }));
    assert.match(printed, /^ {2}the token address: "http:\/\/127\.0\.0\.1:\d+\/token"$/m);
    assert.ok(!printed.includes('BEGIN PRIVATE KEY'), 'no secret is printed');
    const pin = Object.fromEntries(
      [...printed.matchAll(/^(LF_SECRET__ACME__LF_TOKEN_[A-Z_]+)=(.*)$/gm)].map(([, name, value]) => [name ?? '', (value ?? '').replace(/^'(.*)'$/, '$1')]),
    );
    assert.deepEqual(Object.keys(pin).sort(), ['LF_SECRET__ACME__LF_TOKEN_DECLARATION', 'LF_SECRET__ACME__LF_TOKEN_KEPT_FIELDS', 'LF_SECRET__ACME__LF_TOKEN_KEY_FIELD']);
    assert.match(pin.LF_SECRET__ACME__LF_TOKEN_DECLARATION ?? '', /^[0-9a-f]{64}$/);
    assert.equal(secretsFile(dir).acme, undefined, '--print-pin writes nothing');

    const pinned = await lf(dir, ['run', '--event', EVENT], { env: { ...entry, ...pin } }).done;
    assert.equal(pinned.code, 0, pinned.out);
    assert.equal(fake.exchanges.length, 1);
    assert.ok(fake.exchanges[0]?.verified);
  } finally {
    fake.server.close();
    rmSync(dir, { recursive: true, force: true });
  }
});

test('credential add refuses a digest that is no declaration of the module before asking anything', async () => {
  const fake = await fakeTokenAddress();
  const dir = project();
  try {
    await ok(connect(dir, fake.url));
    const refused = await lf(dir, ['credential', 'add', '--module', 'acme_crm', 'acme', '--approve-declaration', '0'.repeat(64)], { answers: [] }).done;
    assert.notEqual(refused.code, 0, refused.out);
    assert.match(refused.out, /DECLARATION_DIGEST_DIFFERS: --approve-declaration 0{64} is not the digest of any jwtBearer declaration acme_crm holds now/);
    assert.ok(!refused.out.includes('private_key ('), `no question was asked:\n${refused.out}`);
    assert.equal(secretsFile(dir).acme, undefined, 'nothing was written');
  } finally {
    fake.server.close();
    rmSync(dir, { recursive: true, force: true });
  }
});

test('credential add refuses a private key typed into a field other than the key', async () => {
  const fake = await fakeTokenAddress();
  const dir = project();
  try {
    await ok(connect(dir, fake.url));
    const key = pem('pkcs8_2048.pem').replaceAll('\n', '\\n');
    // The key field, then the optional subject.
    const refused = await lf(dir, ['credential', 'add', '--module', 'acme_crm', 'acme'], { answers: [key, EMAIL, key] }).done;
    assert.notEqual(refused.code, 0, refused.out);
    assert.match(refused.out, /PRIVATE_KEY_IN_FIELD: the field subject holds a private key; acme_crm is sent every field but private_key/);
    assert.equal(secretsFile(dir).acme, undefined, 'nothing is written');
  } finally {
    fake.server.close();
    rmSync(dir, { recursive: true, force: true });
  }
});

test('a key pasted as a PEM over many lines is read whole, the next lines answer the next questions, and no line of it is printed', async () => {
  const fake = await fakeTokenAddress();
  const dir = project();
  try {
    await ok(connect(dir, fake.url));
    const key = pem('pkcs8_2048.pem').trim();
    const added = await ok(lf(dir, ['credential', 'add', '--module', 'acme_crm', 'acme'], { answers: [key, EMAIL, 'ceo@corp.example'] }));
    assert.match(added, new RegExp(`^ {2}${key.split('\n').length} lines read$`, 'm'));
    assert.match(added, /^ {4}"iss": "wake@project\.iam\.gserviceaccount\.example"$/m);
    assert.match(added, /^ {4}"sub": "ceo@corp\.example"$/m);
    for (const line of bodyLines(key)) assert.ok(!added.includes(line), `no line of the key is printed:\n${added}`);
    assert.ok(!added.includes('BEGIN PRIVATE KEY'));
    const acme = secretsFile(dir).acme;
    assert.equal(acme?.private_key, key);
    assert.equal(acme?.client_email, EMAIL);
    assert.equal(acme?.subject, 'ceo@corp.example');
  } finally {
    fake.server.close();
    rmSync(dir, { recursive: true, force: true });
  }
});

test('a PEM pasted at the email question is refused at once, and nothing typed is printed', async () => {
  const fake = await fakeTokenAddress();
  const dir = project();
  try {
    await ok(connect(dir, fake.url));
    const key = pem('pkcs8_2048.pem').trim();
    const refused = await lf(dir, ['credential', 'add', '--module', 'acme_crm', 'acme'], { answers: [key, key, 'never asked'] }).done;
    assert.notEqual(refused.code, 0, refused.out);
    assert.match(refused.out, /PRIVATE_KEY_IN_FIELD: the field client_email holds a private key; acme_crm is sent every field but private_key/);
    for (const line of bodyLines(key)) assert.ok(!refused.out.includes(line), `no line of the key is printed:\n${refused.out}`);
    assert.doesNotMatch(refused.out, /with what was typed/);
    assert.doesNotMatch(refused.out, /subject \[optional\]: /, 'the next question is not asked');
    assert.equal(secretsFile(dir).acme, undefined, 'nothing is written');
  } finally {
    fake.server.close();
    rmSync(dir, { recursive: true, force: true });
  }
});

test('connect --yes pins a credential that holds no pin yet, as a first install by a script', async () => {
  const fake = await fakeTokenAddress();
  const dir = project();
  try {
    await ok(connect(dir, fake.url));
    const keyFile = JSON.stringify({ type: 'service_account', private_key: pem('pkcs8_2048.pem'), client_email: EMAIL });
    await ok(lf(dir, ['credential', 'add', '--module', 'acme_crm', 'acme'], { answers: [keyFile, ''] }));
    // As an entry written by hand: no pin.
    const file = join(dir, '.lf/secrets.yaml');
    const entries = parse(readFileSync(file, 'utf8')) as Record<string, Record<string, unknown>>;
    const held = entries.acme;
    assert.ok(held !== undefined);
    delete held.lf_token_declaration;
    delete held.lf_token_key_field;
    delete held.lf_token_kept_fields;
    writeFileSync(file, stringify(entries), { mode: 0o600 });

    const pinned = await ok(connect(dir, fake.url));
    assert.match(pinned, /approved for credential "acme": its next token is made from this declaration/);
    assert.equal(secretsFile(dir).acme?.lf_token_declaration, await printedDigest(dir));
  } finally {
    fake.server.close();
    rmSync(dir, { recursive: true, force: true });
  }
});
